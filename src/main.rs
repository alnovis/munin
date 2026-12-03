mod render;

use std::env;
use std::error::Error as StdError;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;

use munin::model::entry_ids;
use munin::tasks::{TaskId, TaskPatterns, TaskScope};
use munin::time::now_ms;
use munin::trace::Trace;
use munin::{
    Draft, Kind, ListQuery, LoggedRead, Overview, ReadKind, ReadSource, Recorded, Scope, ScopeKind,
    SearchQuery, Store, config, hook, mcp, project, protocol,
};

type CliResult<T> = std::result::Result<T, Box<dyn StdError>>;

#[derive(Parser)]
#[command(name = "munin", version, about = "Local memory for AI coding agents")]
struct Cli {
    /// Database file [env: MUNIN_DB] [default: ~/.munin/munin.db]
    #[arg(long, global = true)]
    db: Option<PathBuf>,

    /// Print JSON instead of text
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Search memory; words are OR-ed, a "quoted phrase" matches in order
    Search {
        #[arg(required = true)]
        query: Vec<String>,
        #[command(flatten)]
        scope: ScopeArgs,
        /// Current project [env: MUNIN_PROJECT] [default: git root or directory name]
        #[arg(long)]
        project: Option<String>,
        /// Include superseded and retracted entries
        #[arg(long)]
        inactive: bool,
        /// Rank on text alone, ignoring age
        #[arg(long)]
        deep: bool,
        /// Number of cards, 1 to 15 [default: 5]
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Show entries with their chain and events
    Show {
        /// 387, #387 or m#387; up to 15
        #[arg(value_parser = entry_id, required = true)]
        ids: Vec<i64>,
    },
    /// Record a new entry
    Add {
        /// decision, architecture, bugfix, note, howto or fact [default with --supersedes: the replaced entry's]
        #[arg(long)]
        kind: Option<Kind>,
        /// One line, at most 200 characters [default with --supersedes: the replaced entry's]
        #[arg(long)]
        summary: Option<String>,
        #[arg(long, conflicts_with = "body_file")]
        body: Option<String>,
        /// Read the body from a file; `-` reads standard input
        #[arg(long)]
        body_file: Option<PathBuf>,
        /// Repeat for several tags, at most 6
        #[arg(long = "tag")]
        tags: Vec<String>,
        /// Id of the entry this one replaces: 387, #387 or m#387
        #[arg(long, value_parser = entry_id)]
        supersedes: Option<i64>,
        /// Current project [env: MUNIN_PROJECT] [default: git root or directory name]
        #[arg(long)]
        project: Option<String>,
        /// Record the entry for this group instead of the project
        #[arg(long)]
        group: Option<String>,
    },
    /// Mark an entry as wrong; it stays readable
    Retract {
        /// 387, #387 or m#387
        #[arg(value_parser = entry_id)]
        id: i64,
        #[arg(long)]
        reason: String,
    },
    /// List tags in use, most recently used first
    Tags {
        #[command(flatten)]
        scope: ScopeArgs,
        /// Current project [env: MUNIN_PROJECT] [default: git root or directory name]
        #[arg(long)]
        project: Option<String>,
        /// Number of tags, 1 to 200 [default: 40]
        #[arg(long)]
        limit: Option<usize>,
    },
    /// List every entry in scope, newest first, without a search query
    List {
        #[command(flatten)]
        scope: ScopeArgs,
        /// Current project [env: MUNIN_PROJECT] [default: git root or directory name]
        #[arg(long)]
        project: Option<String>,
        /// Only entries of this kind: decision, architecture, bugfix, note, howto or fact
        #[arg(long)]
        kind: Option<Kind>,
        /// Only entries with this tag; repeat to require several
        #[arg(long = "tag")]
        tags: Vec<String>,
        /// Include superseded and retracted entries
        #[arg(long)]
        inactive: bool,
        /// At most this many entries [default: all]
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Summarise what memory holds for the current project, for agent context
    Brief {
        /// Current project [env: MUNIN_PROJECT] [default: git root or directory name]
        #[arg(long)]
        project: Option<String>,
    },
    /// Show what memory holds and how it grows: counts, fading entries, weekly records, tags
    Stat {
        #[command(flatten)]
        scope: ScopeArgs,
        /// Current project [env: MUNIN_PROJECT] [default: git root or directory name]
        #[arg(long)]
        project: Option<String>,
    },
    /// List what needs a human look: possible duplicates, fading entries, tag problems
    Review {
        #[command(flatten)]
        scope: ScopeArgs,
        /// Current project [env: MUNIN_PROJECT] [default: git root or directory name]
        #[arg(long)]
        project: Option<String>,
        /// Items per section, 1 to 200 [default: 20]
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Show the task number formats in effect (~/.munin/config.toml or built in)
    Config,
    /// Print the protocol agents follow when using Munin
    Protocol,
    /// Run the MCP server on standard input and output
    Serve,
    /// Manage groups of projects worked on together
    #[command(subcommand)]
    Group(GroupCommand),
    /// Claude Code hooks that remind the agent to record what it learned
    #[command(subcommand)]
    Hook(HookCommand),
}

#[derive(Subcommand)]
enum HookCommand {
    /// Stop hook: reads the hook input on stdin; after a turn that edited
    /// files and recorded nothing, asks the agent once to record
    Stop,
    /// PreCompact hook: prints instructions for the compaction summary
    PreCompact,
    /// UserPromptSubmit hook: reads the hook input on stdin and prints the
    /// entries for task numbers in the prompt (PROJ-123, gh-6, #6)
    Prompt,
}

#[derive(Subcommand)]
enum GroupCommand {
    /// Add projects to a group, creating the group if needed
    Add {
        group: String,
        #[arg(required = true)]
        projects: Vec<String>,
    },
    /// Remove projects from a group
    Remove {
        group: String,
        #[arg(required = true)]
        projects: Vec<String>,
    },
    /// Delete a group; refused while it owns entries
    Delete { group: String },
    /// List all groups, or the groups a project belongs to
    List {
        #[arg(long)]
        project: Option<String>,
    },
}

#[derive(Args)]
struct ScopeArgs {
    /// Where to look [default: group when the project belongs to one, else project]
    #[arg(long, value_enum)]
    scope: Option<ScopeArg>,
    /// Look in this group and its projects
    #[arg(long)]
    group: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum ScopeArg {
    Project,
    Group,
    All,
}

impl ScopeArgs {
    fn resolve(self) -> CliResult<Option<Scope>> {
        let kind = self.scope.map(|scope| match scope {
            ScopeArg::Project => ScopeKind::Project,
            ScopeArg::Group => ScopeKind::Group,
            ScopeArg::All => ScopeKind::All,
        });
        Ok(Scope::from_parts(kind, self.group)?)
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("munin: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> CliResult<()> {
    let json = cli.json;
    match cli.command {
        Command::Protocol => {
            print!("{}", protocol::TEXT);
            return Ok(());
        }
        // Hooks never fail the session: errors mean "say nothing".
        Command::Hook(HookCommand::Stop) => {
            let mut input = String::new();
            let db = cli.db.clone();
            let recorded_since = |since| {
                open_store(db)
                    .ok()
                    .and_then(|s| s.activity_since(since).ok())
            };
            if std::io::stdin().read_to_string(&mut input).is_ok()
                && let Some(output) = hook::stop(&input, recorded_since)
            {
                println!("{output}");
            }
            return Ok(());
        }
        Command::Hook(HookCommand::PreCompact) => {
            println!("{}", hook::PRE_COMPACT);
            return Ok(());
        }
        Command::Hook(HookCommand::Prompt) => {
            let mut input = String::new();
            if std::io::stdin().read_to_string(&mut input).is_err() {
                return Ok(());
            }
            let Ok(patterns) = task_patterns() else {
                return Ok(());
            };
            let Ok(mut store) = open_store(cli.db) else {
                return Ok(());
            };
            if let Some(context) = hook::prompt(&input, &patterns, |id, cwd| {
                task_entries(&mut store, id, cwd)
            }) {
                print!("{context}");
            }
            return Ok(());
        }
        Command::Config => {
            let path = config::config_path(env::var_os(config::ENV_CONFIG), env::var_os("HOME"))?;
            let patterns = TaskPatterns::load(&path)?;
            let source = if patterns.configured {
                format!("from {}", path.display())
            } else {
                format!("built in (no [[task]] rules in {})", path.display())
            };
            print!("Task number formats, {source}:\n{}", patterns.describe());
            return Ok(());
        }
        Command::Stat { .. } | Command::Review { .. } if json => {
            return Err(
                "--json is not supported by stat and review: they print text only, \
                        and that text may change in any release"
                    .into(),
            );
        }
        _ => {}
    }
    let db = db_path(cli.db)?;
    let mut store = open_at(&db)?;

    match cli.command {
        Command::Protocol | Command::Hook(_) | Command::Config => unreachable!("handled above"),
        Command::Serve => {
            let server = mcp::Server::new(
                store,
                env::var(config::ENV_PROJECT).ok(),
                env::current_dir()?,
            );
            // A trace that cannot be opened is reported, but the server runs.
            let trace = env::var_os(config::ENV_TRACE).and_then(|path| {
                Trace::open(Path::new(&path))
                    .map_err(|e| {
                        eprintln!(
                            "munin: {} {}: {e}; serving without a trace",
                            config::ENV_TRACE,
                            Path::new(&path).display()
                        )
                    })
                    .ok()
            });
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let served = runtime.block_on(mcp::serve(server, trace));
            // Stdin is read on a blocking thread that only returns when input
            // ends; after a signal it never does, so do not wait for it.
            runtime.shutdown_background();
            served
        }
        Command::Search {
            query,
            scope,
            project,
            inactive,
            deep,
            limit,
        } => {
            let scope = scope.resolve()?;
            let query = SearchQuery {
                text: query.join(" "),
                project: scoped_project(scope.as_ref(), project.as_deref())?,
                scope,
                include_inactive: inactive,
                deep_history: deep,
                limit,
            };
            let cards = store.search(&query, now_ms())?;
            let hits: Vec<i64> = cards.iter().map(|c| c.id).collect();
            log_read(
                &mut store,
                ReadKind::Search,
                Some(&query.text),
                query.project.as_deref(),
                hits.len(),
                &hits,
            );
            emit(json, &cards[..], render::cards)
        }
        Command::Show { ids } => {
            let ids = entry_ids(None, Some(ids))?;
            let entries = ids
                .iter()
                .map(|&id| store.get(id))
                .collect::<munin::Result<Vec<_>>>()?;
            let project = current_project(None).ok();
            log_read(
                &mut store,
                ReadKind::Get,
                None,
                project.as_deref(),
                entries.len(),
                &ids,
            );
            match &entries[..] {
                [entry] => emit(json, entry, render::entry),
                _ => emit(json, &entries[..], |all| {
                    all.iter().map(render::entry).collect::<Vec<_>>().join("\n")
                }),
            }
        }
        Command::Add {
            kind,
            summary,
            body,
            body_file,
            tags,
            supersedes,
            project,
            group,
        } => {
            let body = match (body, body_file) {
                (Some(body), _) => Some(body),
                (None, Some(path)) => Some(read_body(&path)?),
                (None, None) => None,
            };
            let (new, inherited) = store.complete(Draft {
                project: current_project(project.as_deref())?,
                group,
                kind,
                summary,
                body,
                // An empty list means no --tag was given; with --supersedes the
                // replaced entry's tags are kept.
                tags: (!tags.is_empty()).then_some(tags),
                supersedes,
            })?;
            let id = store.append(&new, now_ms())?;
            let recorded = Recorded {
                inherited,
                ..Recorded::from(store.get(id)?)
            };
            emit(json, &recorded, |e| match e.supersedes {
                Some(old) if !e.inherited.is_empty() => format!(
                    "added m#{}, kept from m#{old}: {}\n",
                    e.id,
                    e.inherited.join(", ")
                ),
                _ => format!("added m#{}\n", e.id),
            })
        }
        Command::Retract { id, reason } => {
            store.retract(id, &reason, now_ms())?;
            emit(json, &Recorded::from(store.get(id)?), |e| {
                format!("retracted m#{}\n", e.id)
            })
        }
        Command::Tags {
            scope,
            project,
            limit,
        } => {
            let scope = scope.resolve()?;
            let project = scoped_project(scope.as_ref(), project.as_deref())?;
            let tags = store.tags(project.as_deref(), scope.as_ref(), limit, now_ms())?;
            emit(json, &tags[..], render::tags)
        }
        Command::List {
            scope,
            project,
            kind,
            tags,
            inactive,
            limit,
        } => {
            let scope = scope.resolve()?;
            let query = ListQuery {
                project: scoped_project(scope.as_ref(), project.as_deref())?,
                scope,
                kind,
                tags,
                include_inactive: inactive,
                limit,
            };
            let listed = store.list(&query, now_ms())?;
            log_read(
                &mut store,
                ReadKind::List,
                None,
                query.project.as_deref(),
                listed.len(),
                &[],
            );
            emit(json, &listed[..], render::listed)
        }
        Command::Brief { project } => {
            let brief = store.brief(&current_project(project.as_deref())?, now_ms())?;
            log_read(
                &mut store,
                ReadKind::Brief,
                None,
                Some(&brief.project),
                brief.durable.len(),
                &[],
            );
            // Custom task formats are not in the protocol, so the agent is told
            // here how numbers are written down.
            let formats = task_patterns()
                .ok()
                .filter(|p| p.configured)
                .map(|p| p.describe());
            emit(json, &brief, |b| {
                let mut text = render::brief(b);
                if let Some(formats) = &formats {
                    text.push_str("Task numbers here are matched and tagged as:\n");
                    text.push_str(formats);
                }
                text
            })
        }
        Command::Stat { scope, project } => {
            let scope = scope.resolve()?;
            let project = scoped_project(scope.as_ref(), project.as_deref())?;
            let stat = store.stat(project.as_deref(), scope.as_ref(), now_ms())?;
            let label = scope_label(&store, scope.as_ref(), project.as_deref())?;
            print!(
                "{}",
                render::stat(&stat, &label, std::fs::metadata(&db)?.len())
            );
            Ok(())
        }
        Command::Review {
            scope,
            project,
            limit,
        } => {
            let scope = scope.resolve()?;
            let project = scoped_project(scope.as_ref(), project.as_deref())?;
            let review = store.review(project.as_deref(), scope.as_ref(), limit, now_ms())?;
            let label = scope_label(&store, scope.as_ref(), project.as_deref())?;
            print!("{}", render::review(&review, &label));
            Ok(())
        }
        Command::Group(command) => run_group(&mut store, command, json),
    }
}

// What a scope covers, in words, for the header of stat and review.
fn scope_label(store: &Store, scope: Option<&Scope>, project: Option<&str>) -> CliResult<String> {
    let project = match (scope, project) {
        (Some(Scope::All), _) | (_, None) => return Ok("all projects and groups".to_owned()),
        (Some(Scope::Group(Some(group))), _) => {
            return Ok(format!(
                "group {} and its projects",
                group.trim().to_lowercase()
            ));
        }
        (Some(Scope::Project), Some(project)) => return Ok(format!("project {project}")),
        (_, Some(project)) => project,
    };
    let groups: Vec<String> = store
        .groups(Some(project))?
        .into_iter()
        .map(|g| g.name)
        .collect();
    Ok(if groups.is_empty() {
        format!("project {project}")
    } else {
        format!("project {project} and its groups {}", groups.join(", "))
    })
}

fn run_group(store: &mut Store, command: GroupCommand, json: bool) -> CliResult<()> {
    let shown = match command {
        GroupCommand::Add { group, projects } => {
            store.add_members(&group, &projects)?;
            group
        }
        GroupCommand::Remove { group, projects } => {
            store.remove_members(&group, &projects)?;
            group
        }
        GroupCommand::Delete { group } => {
            store.delete_group(&group)?;
            if json {
                println!("{}", serde_json::json!({ "deleted": group }));
            } else {
                println!("deleted group {group}");
            }
            return Ok(());
        }
        GroupCommand::List { project } => {
            let groups = store.groups(project.as_deref())?;
            return emit(json, &groups[..], render::groups);
        }
    };
    let groups: Vec<_> = store
        .groups(None)?
        .into_iter()
        .filter(|g| g.name.eq_ignore_ascii_case(shown.trim()))
        .collect();
    emit(json, &groups[..], render::groups)
}

fn open_store(db: Option<PathBuf>) -> CliResult<Store> {
    open_at(&db_path(db)?)
}

fn db_path(db: Option<PathBuf>) -> CliResult<PathBuf> {
    Ok(match db {
        Some(path) => path,
        None => config::db_path(env::var_os(config::ENV_DB), env::var_os("HOME"))?,
    })
}

fn open_at(path: &Path) -> CliResult<Store> {
    let options = config::options(env::var(config::ENV_HALF_LIFE_DAYS).ok())?;
    Ok(Store::open_with(path, options)?)
}

// Active entries tagged with one task number, durable kinds first. Tracker
// keys (proj-123) are unique across projects, so all of memory is listed;
// GitHub numbers (gh-6) repeat in every repository, so only the project of
// the working directory.
fn task_entries(store: &mut Store, id: &TaskId, cwd: &str) -> Overview {
    let (project, scope) = match id.scope {
        TaskScope::All => (None, Some(Scope::All)),
        TaskScope::Project => {
            let from_env = env::var(config::ENV_PROJECT).ok();
            match project::resolve(None, from_env.as_deref(), Path::new(cwd)) {
                Ok(project) => (Some(project), None),
                Err(_) => return Overview::default(),
            }
        }
    };
    let query = ListQuery {
        project,
        scope,
        kind: None,
        tags: vec![id.tag.clone()],
        include_inactive: false,
        limit: Some(hook::TASK_ENTRIES),
    };
    let overview = store.overview(&query, now_ms()).unwrap_or_default();
    log_read(
        store,
        ReadKind::List,
        None,
        query.project.as_deref(),
        overview.returned,
        &[],
    );
    overview
}

// Records a read in the usage log. A read that cannot be logged still
// prints its result, so the error is dropped here.
fn log_read(
    store: &mut Store,
    kind: ReadKind,
    query: Option<&str>,
    project: Option<&str>,
    results: usize,
    hits: &[i64],
) {
    let read = LoggedRead {
        session: None,
        source: ReadSource::Cli,
        kind,
        query,
        project,
        results,
        hits,
        conversation: None,
    };
    let _ = store.record_read(&read, now_ms());
}

/// An entry id as it may be typed: `387`, `#387`, or `m#387` as Munin prints
/// it.
fn entry_id(raw: &str) -> Result<i64, String> {
    let digits = raw
        .strip_prefix("m#")
        .or_else(|| raw.strip_prefix('#'))
        .unwrap_or(raw);
    digits
        .parse()
        .map_err(|_| format!("{raw:?} is not an entry id; write 387, #387 or m#387"))
}

fn task_patterns() -> CliResult<TaskPatterns> {
    let path = config::config_path(env::var_os(config::ENV_CONFIG), env::var_os("HOME"))?;
    Ok(TaskPatterns::load(&path)?)
}

// Scope `all` does not depend on the project, so without an explicit one it
// must not fail in a directory that names no project, such as `/`.
fn scoped_project(scope: Option<&Scope>, explicit: Option<&str>) -> CliResult<Option<String>> {
    if matches!(scope, Some(Scope::All)) && explicit.is_none() {
        return Ok(None);
    }
    Ok(Some(current_project(explicit)?))
}

fn current_project(explicit: Option<&str>) -> CliResult<String> {
    let from_env = env::var(config::ENV_PROJECT).ok();
    Ok(project::resolve(
        explicit,
        from_env.as_deref(),
        &env::current_dir()?,
    )?)
}

fn read_body(path: &Path) -> CliResult<String> {
    if path == Path::new("-") {
        let mut body = String::new();
        std::io::stdin().read_to_string(&mut body)?;
        Ok(body)
    } else {
        std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()).into())
    }
}

fn emit<T: Serialize + ?Sized>(
    json: bool,
    value: &T,
    text: impl Fn(&T) -> String,
) -> CliResult<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        print!("{}", text(value));
    }
    Ok(())
}
