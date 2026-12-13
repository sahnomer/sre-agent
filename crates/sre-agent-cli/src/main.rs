//! `sre-agent` — AI incident investigator for AWS/EKS with a first-class eval harness.

mod mcp;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use sre_agent_core::agent::{AgentConfig, Investigator};
use sre_agent_core::alert::Alert;
use sre_agent_core::config::Config;
use sre_agent_core::eval::{self, EvalOptions, LlmFactory, Scorecard, baselines};
use sre_agent_core::evidence::fixture::FixtureBundle;
use sre_agent_core::evidence::{ToolContext, Toolbox};
use sre_agent_core::llm::LlmClient;
use sre_agent_core::prompt::DEFAULT_CATEGORIES;
use sre_agent_core::scenario::{Case, Catalog, Expected, synthetic_alert};
use sre_agent_core::time::TimeWindow;
use sre_agent_live::BedrockClient;

#[derive(Parser)]
#[command(
    name = "sre-agent",
    version,
    about = "AI incident investigator for AWS/EKS — with an eval harness that measures how often it is right."
)]
struct Cli {
    /// Config file (TOML). See config/sre-agent.example.toml.
    #[arg(long, global = true, env = "SRE_AGENT_CONFIG")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Investigate one alert (live sources from the config) or one fixture directory.
    Investigate(InvestigateArgs),
    /// Run the agent over the scenario catalog and score it.
    Eval(EvalArgs),
    /// Compare two eval scorecards (model A vs B, prompt v1 vs v2).
    Compare {
        /// Baseline scorecard.json
        a: PathBuf,
        /// Candidate scorecard.json
        b: PathBuf,
        /// Also write the comparison as Markdown.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Serve the evidence tools over MCP (stdio).
    Mcp {
        /// Serve tools over a fixture directory instead of live sources.
        #[arg(long)]
        fixture: Option<PathBuf>,
    },
    /// List or call evidence tools directly (debugging, demos).
    Tools {
        #[arg(long)]
        fixture: Option<PathBuf>,
        #[command(subcommand)]
        action: ToolsAction,
    },
    /// List discovered scenarios and their variants.
    Scenarios {
        #[arg(long, default_value = "scenarios")]
        scenarios: PathBuf,
    },
}

#[derive(Subcommand)]
enum ToolsAction {
    List,
    Call {
        name: String,
        /// Tool arguments as JSON.
        #[arg(long, default_value = "{}")]
        args: String,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
enum LlmChoice {
    /// Amazon Bedrock Converse API (costs money).
    Bedrock,
    /// Scripted upper bound that copies expected.json (harness self-test, no LLM).
    Oracle,
    /// Scripted "blame the latest deploy" heuristic baseline (no LLM).
    BlameDeploy,
}

#[derive(Args, Clone)]
struct AgentArgs {
    /// Which LLM backend to use. Required on purpose: `bedrock` costs money, so it is never a default.
    #[arg(long, value_enum)]
    llm: LlmChoice,
    /// Bedrock model id or inference profile id (overrides config / SRE_AGENT_MODEL_ID).
    #[arg(long)]
    model_id: Option<String>,
    /// AWS region for Bedrock.
    #[arg(long)]
    region: Option<String>,
    /// Replace the built-in system prompt (prompt A/B testing).
    #[arg(long)]
    prompt_file: Option<PathBuf>,
    /// Model turns per investigation (default 16).
    #[arg(long)]
    max_steps: Option<usize>,
    /// Input + output token budget per investigation (default 400000).
    #[arg(long)]
    max_tokens: Option<u64>,
    /// Disable Bedrock prompt caching (for models without cache-point support).
    #[arg(long)]
    no_prompt_cache: bool,
}

#[derive(Args)]
struct InvestigateArgs {
    /// Alertmanager webhook payload or CloudWatch alarm (SNS) message.
    #[arg(long)]
    alert: Option<PathBuf>,
    /// Scenario fixture directory to investigate offline.
    #[arg(long)]
    fixture: Option<PathBuf>,
    /// Scenario catalog, used to extend the category taxonomy.
    #[arg(long, default_value = "scenarios")]
    scenarios: PathBuf,
    /// Write the Markdown report here (default: stdout).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Write the full investigation (report, ledger, usage) as JSON.
    #[arg(long)]
    json: Option<PathBuf>,
    #[command(flatten)]
    agent: AgentArgs,
}

#[derive(Args)]
struct EvalArgs {
    #[arg(long, default_value = "scenarios")]
    scenarios: PathBuf,
    /// Include scenarios that do not list sre-agent in `consumers`.
    #[arg(long)]
    all: bool,
    /// Only cases whose `scenario/variant` contains this string, or whose scenario category (aws, kubernetes, …) equals it.
    #[arg(long)]
    filter: Option<String>,
    /// Run every case N times (measures variance; scorecards aggregate repeats).
    #[arg(long, default_value_t = 1)]
    repeat: usize,
    /// Cases investigated in parallel.
    #[arg(long, default_value_t = 2)]
    concurrency: usize,
    /// Run label (defaults to the model / baseline name).
    #[arg(long)]
    label: Option<String>,
    /// Output directory (default eval-results/<label>-<timestamp>).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Stop starting new cases once estimated spend reaches this many USD.
    #[arg(long)]
    max_cost_usd: Option<f64>,
    #[command(flatten)]
    agent: AgentArgs,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_env("SRE_AGENT_LOG").unwrap_or_else(|_| "warn".into()))
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let mut config = Config::load(cli.config.as_deref())?;
    match cli.command {
        Command::Investigate(args) => investigate(&mut config, args).await,
        Command::Eval(args) => run_eval(&mut config, args).await,
        Command::Compare { a, b, out } => {
            let cmp = eval::compare(&Scorecard::load(&a)?, &Scorecard::load(&b)?);
            println!("{}", cmp.render_terminal());
            if let Some(out) = out {
                std::fs::write(&out, cmp.to_markdown())?;
                eprintln!("wrote {}", out.display());
            }
            Ok(())
        }
        Command::Mcp { fixture } => {
            let (toolbox, ctx) = toolbox_for(&config, fixture.as_deref()).await?;
            eprintln!("sre-agent MCP server: {} tools on stdio", toolbox.specs().len());
            mcp::EvidenceServer::new(toolbox, ctx).serve_stdio().await
        }
        Command::Tools { fixture, action } => {
            let (toolbox, ctx) = toolbox_for(&config, fixture.as_deref()).await?;
            match action {
                ToolsAction::List => {
                    for t in toolbox.specs() {
                        println!("{:<28} {}", t.name, t.description);
                    }
                }
                ToolsAction::Call { name, args } => {
                    let args: serde_json::Value = serde_json::from_str(&args).context("--args must be JSON")?;
                    let out = toolbox.call(&name, &args, &ctx).await;
                    println!("{}", out.content);
                    if out.is_error {
                        std::process::exit(1);
                    }
                }
            }
            Ok(())
        }
        Command::Scenarios { scenarios } => {
            let cat = Catalog::discover(&scenarios)?;
            for (spec, dir) in &cat.scenarios {
                let mark = if spec.consumers.iter().any(|c| c == "sre-agent") {
                    "*"
                } else {
                    " "
                };
                println!("{mark} {:<40} {} ({})", spec.id, spec.title, dir.display());
                for v in &spec.variants {
                    let runnable = cat.cases.iter().any(|c| c.scenario.id == spec.id && c.variant == v.id);
                    println!("    {} {}", if runnable { "-" } else { "x" }, v.id);
                }
            }
            for w in &cat.warnings {
                eprintln!("warning: {w}");
            }
            println!(
                "\n* = consumed by sre-agent · x = no fixtures/expected.json · {} runnable case(s)",
                cat.cases.len()
            );
            Ok(())
        }
    }
}

/// Toolbox over a fixture directory or the configured live sources.
async fn toolbox_for(config: &Config, fixture: Option<&Path>) -> anyhow::Result<(Toolbox, ToolContext)> {
    match fixture {
        Some(dir) => {
            let bundle = FixtureBundle::load(dir)?;
            let window = TimeWindow::unbounded(bundle.anchor_time());
            Ok((
                bundle
                    .toolbox()
                    .with_max_output_chars(config.budget.max_tool_output_chars),
                ToolContext { window },
            ))
        }
        None => {
            let now = chrono::Utc::now();
            let window = TimeWindow::around(now, chrono::Duration::hours(2), chrono::Duration::minutes(5));
            Ok((
                sre_agent_live::live_toolbox(config, window).await?,
                ToolContext { window },
            ))
        }
    }
}

fn apply_agent_args(config: &mut Config, a: &AgentArgs) {
    if let Some(m) = &a.model_id {
        config.llm.model_id = m.clone();
    }
    if let Some(r) = &a.region {
        config.llm.region = Some(r.clone());
    }
    if let Some(s) = a.max_steps {
        config.budget.max_steps = s;
    }
    if let Some(t) = a.max_tokens {
        config.budget.max_total_tokens = t;
    }
}

/// Builds the agent config. `with_defaults` merges the built-in taxonomy into `categories`;
/// eval runs use the catalog's categories (plus "other") as a closed label set instead, so
/// near-synonyms from the built-in list cannot cost a category match.
fn agent_config(
    config: &Config,
    a: &AgentArgs,
    mut categories: Vec<String>,
    with_defaults: bool,
) -> anyhow::Result<AgentConfig> {
    let extra: &[&str] = if with_defaults { DEFAULT_CATEGORIES } else { &["other"] };
    for c in extra {
        if !categories.iter().any(|x| x == c) {
            categories.push(c.to_string());
        }
    }
    categories.sort();
    let system_prompt = a
        .prompt_file
        .as_ref()
        .map(|p| std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display())))
        .transpose()?;
    Ok(AgentConfig {
        budget: config.budget.budget(),
        max_output_tokens: config.llm.max_output_tokens,
        temperature: config.llm.temperature,
        system_prompt,
        categories,
        ..AgentConfig::default()
    })
}

async fn bedrock(config: &Config, a: &AgentArgs) -> Arc<dyn LlmClient> {
    Arc::new(BedrockClient::from_config(&config.llm, !a.no_prompt_cache).await)
}

fn scripted(choice: LlmChoice, expected: Option<&Expected>) -> anyhow::Result<Arc<dyn LlmClient>> {
    Ok(match choice {
        LlmChoice::Oracle => {
            let e = expected.context("--llm oracle needs a fixture with expected.json")?;
            Arc::new(baselines::oracle(e.clone()))
        }
        LlmChoice::BlameDeploy => Arc::new(baselines::blame_latest_deploy()),
        LlmChoice::Bedrock => unreachable!("bedrock is not scripted"),
    })
}

async fn investigate(config: &mut Config, args: InvestigateArgs) -> anyhow::Result<()> {
    apply_agent_args(config, &args.agent);
    let catalog_categories = Catalog::discover(&args.scenarios)
        .map(|c| c.categories())
        .unwrap_or_default();
    let agent_cfg = agent_config(config, &args.agent, catalog_categories, true)?;

    let file_alert = args
        .alert
        .as_ref()
        .map(|p| -> anyhow::Result<Alert> {
            let raw = std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
            Ok(Alert::parse(&raw)?)
        })
        .transpose()?;

    let (toolbox, alert, window, expected) = match &args.fixture {
        Some(dir) => {
            let bundle = FixtureBundle::load(dir)?;
            let anchor = bundle.anchor_time();
            let expected: Option<Expected> = std::fs::read_to_string(dir.join("expected.json"))
                .ok()
                .and_then(|r| serde_json::from_str(&r).ok());
            let mut alert = match file_alert.or_else(|| bundle.alert.clone()) {
                Some(a) => a,
                None => {
                    let spec_path = dir.parent().and_then(Path::parent).map(|p| p.join("scenario.yaml"));
                    let spec = spec_path
                        .and_then(|p| std::fs::read_to_string(p).ok())
                        .and_then(|raw| serde_yaml_from_str(&raw))
                        .context("fixture has no alert.json and no scenario.yaml two levels up; pass --alert")?;
                    synthetic_alert(&spec)
                }
            };
            alert.started_at.get_or_insert(anchor);
            let tb = bundle
                .toolbox()
                .with_max_output_chars(config.budget.max_tool_output_chars);
            (tb, alert, TimeWindow::unbounded(anchor), expected)
        }
        None => {
            let Some(alert) = file_alert else {
                bail!("pass --alert <file> and/or --fixture <dir>")
            };
            let anchor = alert.started_at.unwrap_or_else(chrono::Utc::now);
            let window = TimeWindow::around(anchor, chrono::Duration::hours(2), chrono::Duration::minutes(30));
            (sre_agent_live::live_toolbox(config, window).await?, alert, window, None)
        }
    };

    let llm = match args.agent.llm {
        LlmChoice::Bedrock => bedrock(config, &args.agent).await,
        other => scripted(other, expected.as_ref())?,
    };
    eprintln!(
        "investigating '{}' with {} ({} tools)…",
        alert.title,
        llm.model_id(),
        toolbox.specs().len()
    );
    let investigation = Investigator::new(llm, toolbox, agent_cfg)
        .investigate(&alert, window)
        .await;
    let md = investigation.to_markdown();
    match &args.out {
        Some(p) => {
            std::fs::write(p, &md)?;
            eprintln!("wrote {}", p.display());
        }
        None => println!("{md}"),
    }
    if let Some(p) = &args.json {
        std::fs::write(p, serde_json::to_string_pretty(&investigation)?)?;
        eprintln!("wrote {}", p.display());
    }
    if let Some(e) = &expected
        && args.fixture.is_some()
    {
        let s = eval::score(investigation.report.as_ref(), &investigation.evidence, e);
        eprintln!(
            "score vs expected.json: {} · composite {:.2} · category {} · red herring {}",
            if s.passed { "PASS" } else { "FAIL" },
            s.composite,
            if s.category_match { "match" } else { "MISMATCH" },
            if s.red_herring_blamed() { "BLAMED" } else { "ok" }
        );
    }
    Ok(())
}

fn serde_yaml_from_str(raw: &str) -> Option<sre_agent_core::scenario::ScenarioSpec> {
    sre_agent_core::scenario::parse_scenario_yaml(raw).ok()
}

async fn run_eval(config: &mut Config, args: EvalArgs) -> anyhow::Result<()> {
    apply_agent_args(config, &args.agent);
    let catalog = Catalog::discover(&args.scenarios)?;
    for w in &catalog.warnings {
        eprintln!("warning: skipping malformed scenario: {w}");
    }
    let cases = catalog.select(args.all, args.filter.as_deref());
    if cases.is_empty() {
        bail!(
            "no runnable cases selected in {} (use --all to include scenarios not consumed by sre-agent)",
            args.scenarios.display()
        );
    }
    let agent_cfg = agent_config(config, &args.agent, catalog.categories(), false)?;

    let factory: LlmFactory = match args.agent.llm {
        LlmChoice::Bedrock => {
            let client = bedrock(config, &args.agent).await;
            eprintln!(
                "LIVE eval: {} case(s) × {} repeat(s) against Bedrock model {} — this calls Bedrock and costs money.",
                cases.len(),
                args.repeat,
                client.model_id()
            );
            Arc::new(move |_: &Case| client.clone())
        }
        LlmChoice::Oracle => Arc::new(|c: &Case| Arc::new(baselines::oracle(c.expected.clone())) as Arc<dyn LlmClient>),
        LlmChoice::BlameDeploy => Arc::new(|_: &Case| Arc::new(baselines::blame_latest_deploy()) as Arc<dyn LlmClient>),
    };
    let label = args.label.clone().unwrap_or_else(|| match args.agent.llm {
        LlmChoice::Bedrock => config.llm.model_id.replace([':', '/'], "_"),
        LlmChoice::Oracle => "oracle".into(),
        LlmChoice::BlameDeploy => "blame-deploy".into(),
    });
    let out = args.out.clone().unwrap_or_else(|| {
        PathBuf::from("eval-results").join(format!("{label}-{}", chrono::Utc::now().format("%Y%m%dT%H%M%SZ")))
    });
    let opts = EvalOptions {
        label,
        repeat: args.repeat.max(1),
        concurrency: args.concurrency.max(1),
        agent: agent_cfg,
        max_tool_output_chars: config.budget.max_tool_output_chars,
        artifacts_dir: Some(out.clone()),
        max_cost_usd: args.max_cost_usd,
    };
    let card = eval::run_eval(cases, catalog.skipped.clone(), factory, &opts).await;
    println!("{}", card.render_terminal());
    eprintln!(
        "\nwrote {}/scorecard.json, scorecard.md and per-case reports in {}/cases",
        out.display(),
        out.display()
    );
    Ok(())
}
