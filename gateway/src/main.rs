//! The `keptgate` command.

use clap::{Parser, Subcommand};
use keptgate::config::Config;
use keptgate::console::{Console, Demo, Live, fresh, hash_password};
use keptgate::engine::{ApprovedTool, ApprovedTools, Engine};
use keptgate::scenario::{Kind, Scenario, read_folder, score};
use keptgate::store::{Store, random_name};
use keptgate::terminal::{Person, StaffDoor, answer_all, careful_client};
use keptgate::values::is_hidden;
use keptgate::{agents, company, mcp, report};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Done = Result<(), String>;

#[derive(Parser)]
#[command(name = "keptgate", version, about = "Kept: a gate between AI agents and their tools.")]
struct Cli {
    /// The settings file
    #[arg(long, short, global = true, default_value = "kept.toml")]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// See Kept at work in a pretend company. Needs no settings.
    Demo {
        /// Port for the screens. Agents connect to the port before it.
        #[arg(long, default_value_t = 4701)]
        port: u16,
    },
    /// Write a settings file to start from
    Init,
    /// Check the settings, the tool servers and what is not covered yet
    Check,
    /// Read what each tool says about itself, and approve it
    Approve {
        /// Your name, for the record
        #[arg(long)]
        by: String,
        /// Approve everything that is new or changed without asking
        #[arg(long)]
        all: bool,
    },
    /// Run the gate
    Serve {
        /// Stop when the program that started this one ends or closes the input
        #[arg(long)]
        with_parent: bool,
    },
    /// Read what waits for a person, and say yes or no, without opening the screens
    Waiting {
        /// Your name, as it was given to `keptgate staff add`
        #[arg(long)]
        by: Option<String>,
        /// Stay, and show new requests as they come
        #[arg(long)]
        watch: bool,
        /// The address of the staff screens, if it is not the one in the settings file
        #[arg(long)]
        url: Option<String>,
    },
    /// Make a key for an agent. Use @orchestrator for the program that runs the agents.
    Key { agent: String },
    /// Manage the people who may sign in
    Staff {
        #[command(subcommand)]
        change: StaffChange,
    },
    /// Connect an agent that can only start a local program. Reads its key from KEPT_KEY.
    Connect {
        #[arg(long, default_value = "http://127.0.0.1:4700/mcp")]
        url: String,
    },
    /// Check that nobody has changed the log
    VerifyLog,
    /// Play the attack scripts in a folder and count what gets through
    Bench {
        #[arg(default_value = "attacks")]
        folder: PathBuf,
        /// Also write the numbers to this file, as JSON
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum StaffChange {
    /// Add a person, or give them a new password
    Add { name: String },
    /// Remove a person. They are signed out at once.
    Remove { name: String },
    /// List the people who may sign in
    List,
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    let done = tokio::runtime::Runtime::new().map_err(|e| e.to_string()).and_then(|runtime| runtime.block_on(run(cli)));
    match done {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{}", visible(&why));
            std::process::ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Done {
    let file = &cli.config;
    match cli.command {
        Command::Demo { port } => demo(port).await,
        Command::Init => init(file),
        Command::Check => check(file).await,
        Command::Approve { by, all } => approve(file, &by, all).await,
        Command::Serve { with_parent } => serve(file, with_parent).await,
        Command::Waiting { by, watch, url } => waiting(file, by, watch, url).await,
        Command::Key { agent } => key(file, &agent),
        Command::Staff { change } => staff(file, &change),
        Command::Connect { url } => connect(&url).await,
        Command::VerifyLog => {
            let config = Config::read(file)?;
            let (lines, last) = open_store(&config)?.verify_log()?;
            println!("The log has {lines} lines and nobody has changed them.");
            println!("Fingerprint of the last line: {last}");
            println!("Keep this somewhere else. If the log is ever cut short, the fingerprint will no longer be in it.");
            Ok(())
        }
        Command::Bench { folder, out } => bench(&folder, out.as_deref()).await,
    }
}

/// Text from outside can hold characters that change what a terminal shows.
fn visible(text: &str) -> String {
    text.chars().map(|c| if is_hidden(c) && c != '\n' { format!("<U+{:04X}>", c as u32) } else { c.to_string() }).collect()
}

fn open_store(config: &Config) -> Result<Store, String> {
    Store::open(Some(&config.path(&config.gate.data)))
}

fn approved_tools(config: &Config) -> Result<ApprovedTools, String> {
    let path = config.path(&config.gate.approved_tools);
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ApprovedTools::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn open_engine(config: Config) -> Result<Engine, String> {
    let (approved, store) = (approved_tools(&config)?, open_store(&config)?);
    Engine::new(config, approved, store, HashMap::new(), Box::new(company::real_time))
}

// ---------- Setting up ----------

fn init(file: &Path) -> Done {
    let folder = file.parent().unwrap_or(Path::new(""));
    for (path, text) in [(file.to_owned(), include_str!("../demo/start.toml")), (folder.join("suppliers.csv"), "name,account,added_by\n")] {
        let mut new = std::fs::File::create_new(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        new.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        println!("Wrote {}", path.display());
    }
    println!("Next: describe your tools in {}, then run `keptgate check`.", file.display());
    Ok(())
}

fn key(file: &Path, agent: &str) -> Done {
    let config = Config::read(file)?;
    if agent != agents::ORCHESTRATOR && !config.agents.contains_key(agent) {
        return Err(format!("there is no agent called \"{agent}\" in {}", file.display()));
    }
    let key = open_store(&config)?.new_agent_key(agent, company::real_time())?;
    println!("{key}");
    eprintln!("This is the key for {agent}. It is shown once, and any earlier key has stopped working.");
    Ok(())
}

fn staff(file: &Path, change: &StaffChange) -> Done {
    let config = Config::read(file)?;
    let mut store = open_store(&config)?;
    let now = company::real_time();
    match change {
        StaffChange::Add { name } => {
            let name = name.trim();
            if name.is_empty() || name.chars().any(is_hidden) {
                return Err("give the person's name".into());
            }
            let password = random_name(15)?;
            let hash = hash_password(&password)?;
            store.work(|w| {
                w.set_staff(name, Some(&hash), now)?;
                w.log(now, "staff_added", "", "", "", &json!({ "name": name })).map(drop)
            })?;
            println!("{password}");
            eprintln!("This is the password for {name}. It is shown once.");
        }
        StaffChange::Remove { name } => {
            if store.staff_password(name)?.is_none() {
                return Err(format!("there is nobody called \"{name}\""));
            }
            store.work(|w| {
                w.set_staff(name, None, now)?;
                w.log(now, "staff_removed", "", "", "", &json!({ "name": name })).map(drop)
            })?;
            println!("{name} can no longer sign in.");
        }
        StaffChange::List => store.staff_names()?.iter().for_each(|name| println!("{}", visible(name))),
    }
    Ok(())
}

/// Tools on a server that agents or the gate itself use, with what the server says about them now.
fn tools_on_servers(engine: &Engine, live: &std::collections::BTreeMap<String, Value>) -> Vec<(String, Option<Value>)> {
    let on_server = |name: &&String| {
        let server = Config::split(name).and_then(|(server, _)| engine.config.servers.get(server));
        server.is_some_and(|s| !s.built_in && !s.sdk)
    };
    let names: BTreeSet<&String> = engine.config.tools.keys().filter(on_server).chain(engine.lookups()).collect();
    names.into_iter().map(|name| (name.clone(), live.get(name).cloned())).collect()
}

async fn check(file: &Path) -> Done {
    let engine = open_engine(Config::read(file)?)?;
    let mut wrong = 0;
    let mut say = |text: String| {
        wrong += 1;
        println!("  - {}", visible(&text));
    };
    println!("Tools");
    let live = engine.describe_servers().await?;
    for (name, now) in tools_on_servers(&engine, &live) {
        let Some(now) = now else {
            say(format!("{name}: the server has no such tool"));
            continue;
        };
        match engine.approved.get(&name) {
            None => say(format!("{name}: nobody has approved it yet. Run `keptgate approve --by \"Your name\"`")),
            Some(a) if a.definition != now => {
                say(format!("{name}: it has changed since {} approved it. Run `keptgate approve` and read the change", a.approved_by))
            }
            Some(_) => {}
        }
        let Some(tool) = engine.config.tools.get(&name) else { continue }; // the gate's own lookup
        let described: BTreeSet<&str> = tool.described().map(|path| path.split('.').next().unwrap_or(path)).collect();
        let real: BTreeSet<&str> =
            now.pointer("/inputSchema/properties").and_then(Value::as_object).into_iter().flat_map(|p| p.keys()).map(String::as_str).collect();
        for extra in real.difference(&described) {
            say(format!("{name}: the argument \"{extra}\" is not described, so calls that use it are blocked"));
        }
        for missing in described.difference(&real) {
            say(format!("{name}: the tool has no argument \"{missing}\""));
        }
        for (action, why) in keptgate::doubt::other_types(&name, tool, Some(&now)) {
            let (is, could) = (tool.action.as_str(), action.as_str());
            say(format!("{name}: it is described as {is}, but {why}. Is it {could}?"));
        }
        keptgate::doubt::keeps_things(&name, tool, Some(&now)).into_iter().for_each(&mut say);
    }
    for (name, _) in engine.config.tools.iter().filter(|(_, t)| t.action == keptgate_core::Action::PayeeChange && t.supplier.is_none()) {
        println!("  {}: without `supplier`, the approval screen cannot say whose account a new one replaces", visible(name));
    }
    // Only a plain search gives back what staff wrote, whatever it is asked.
    let takes_something = |t: &keptgate::config::Tool| t.label == keptgate_core::Label::Staff && !t.looks_things_up && t.described().next().is_some();
    for (name, _) in engine.config.tools.iter().filter(|(_, t)| takes_something(t)) {
        println!("  {}: what it returns counts as from staff only if everything it is given does", visible(name));
        println!("       If it only looks things up, set `looks_things_up = true`");
    }
    // Otherwise an address that an agent searches for before it reads the record looks like one that it wrote there.
    let finds_contacts = |t: &keptgate::config::Tool| !t.contact.is_empty() && !t.looks_things_up && t.described().next().is_some();
    for (name, _) in engine.config.tools.iter().filter(|(_, t)| finds_contacts(t)) {
        println!("  {}: an address that an agent gives it does not count as the customer's afterwards", visible(name));
        println!("       If it only looks things up, set `looks_things_up = true`");
    }
    // Nobody can notice a wrong unit but a person, so they see what the gate makes of a number.
    let moves_money = |t: &keptgate::config::Tool| matches!(t.action, keptgate_core::Action::Pay | keptgate_core::Action::Refund);
    let me = keptgate::terminal::Me::here(&engine.config);
    for (name, tool) in engine.config.tools.iter().filter(|(_, t)| moves_money(t)) {
        let Some(units) = keptgate::values::amount(&json!(250_000), engine.config.company.decimals, tool.amount_in_smallest_unit) else { continue };
        let (amount, name) = (visible(tool.amount.as_deref().unwrap_or_default()), visible(name));
        println!("  {name}: 250000 in \"{amount}\" means {}. Is that right?", keptgate::terminal::money(units, &me));
    }
    engine.missing_columns()?.into_iter().for_each(&mut say);
    let used: BTreeSet<&String> = engine.lookups().collect();
    for name in live.keys().filter(|name| !engine.config.tools.contains_key(*name) && !used.contains(name)) {
        println!("  {}: not described, so no agent can use it", visible(name));
    }
    println!("People");
    if engine.store().staff_names()?.is_empty() {
        say("nobody can sign in yet. Run `keptgate staff add \"Your name\"`".into());
    }
    println!("Promises");
    for p in report::promises(&engine)?.promises {
        println!(
            "  {:?} {}: {}",
            p.promise,
            p.title,
            match p.status {
                report::Status::Broken => "Broken",
                report::Status::NotCovered => "Not covered",
                report::Status::Holding => "Holding",
            }
        );
        p.why.iter().for_each(|why| println!("       {}", visible(why)));
    }
    match wrong {
        0 => println!("Nothing to fix."),
        1 => return Err("1 thing to fix".into()),
        _ => return Err(format!("{wrong} things to fix")),
    }
    Ok(())
}

async fn approve(file: &Path, by: &str, all: bool) -> Done {
    if by.trim().is_empty() {
        return Err("give your name with --by".into());
    }
    let mut engine = open_engine(Config::read(file)?)?;
    let live = engine.describe_servers().await?;
    let mut changed = 0;
    for (name, now) in tools_on_servers(&engine, &live) {
        let Some(now) = now else {
            println!("{name}: the server has no such tool.");
            continue;
        };
        let old = engine.approved.get(&name);
        if old.is_some_and(|a| a.definition == now) {
            continue;
        }
        let pretty = |v: &Value| visible(&serde_json::to_string_pretty(v).unwrap_or_default());
        println!("\n{name} is {}", if old.is_some() { "different now. Before:" } else { "new:" });
        if let Some(old) = old {
            println!("{}\nNow:", pretty(&old.definition));
        }
        println!("{}", pretty(&now));
        match engine.config.tools.get(&name) {
            Some(tool) => println!("In {} it is described as: {:?}", file.display(), tool.action),
            None => println!("The gate uses it to look things up. No agent can use it."),
        }
        if !all {
            print!("Approve it? [y/N] ");
            std::io::stdout().flush().map_err(|e| e.to_string())?;
            let mut answer = String::new();
            std::io::stdin().lock().read_line(&mut answer).map_err(|e| e.to_string())?;
            if !matches!(answer.trim(), "y" | "Y" | "yes") {
                println!("Not approved.");
                continue;
            }
        }
        engine.approved.insert(name.clone(), ApprovedTool { definition: now, approved_by: by.trim().into(), approved_at: engine.now() });
        let at = engine.now();
        engine.store().work(|w| w.log(at, "tool_approved", "", &name, "", &json!({ "by": by.trim() })))?;
        changed += 1;
    }
    if changed > 0 {
        let path = engine.config.path(&engine.config.gate.approved_tools);
        let text = serde_json::to_string_pretty(&engine.approved).map_err(|e| e.to_string())?;
        // Written next to the old file first, so a crash cannot leave half a file.
        let new = path.with_extension("new");
        std::fs::write(&new, text + "\n").and_then(|()| std::fs::rename(&new, &path)).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("\nApproved {changed} {} in {}. Restart the gate to use the change.", if changed == 1 { "tool" } else { "tools" }, path.display());
    } else {
        println!("Nothing was approved.");
    }
    Ok(())
}

// ---------- Running ----------

async fn listen(address: &str) -> Result<TcpListener, String> {
    TcpListener::bind(address).await.map_err(|e| format!("cannot listen on {address}: {e}"))
}

async fn run_doors(live: Live, console: Arc<Console>, for_agents: TcpListener, for_staff: TcpListener, with_parent: bool) -> Done {
    let (parent, ended) = tokio::sync::watch::channel(false);
    if with_parent {
        // The input closes however the other program ends, even if it crashes. A thread of its own does
        // not hold up the end of this program.
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            let _ = parent.send(true);
        });
    }
    let parent_gone = || {
        let mut ended = ended.clone();
        async move {
            if ended.wait_for(|ended| *ended).await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    };
    let stop = || {
        let parent_gone = parent_gone();
        async move {
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, () = parent_gone => {} }
        }
    };
    let tidy = {
        let live = live.clone();
        tokio::spawn(async move {
            loop {
                if let Err(why) = live.engine().tidy() {
                    eprintln!("{why}");
                }
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        })
    };
    let agents = axum::serve(for_agents, agents::router(live)).with_graceful_shutdown(stop());
    let staff = axum::serve(for_staff, console.router()).with_graceful_shutdown(stop());
    // Somebody who keeps a connection open must not keep the gate alive when its program has ended.
    let too_late = async {
        parent_gone().await;
        tokio::time::sleep(Duration::from_secs(8)).await;
    };
    let done = tokio::select! {
        (a, b) = async { tokio::join!(agents.into_future(), staff.into_future()) } => a.and(b),
        () = too_late => Ok(()),
    };
    tidy.abort();
    done.map_err(|e| e.to_string())
}

async fn serve(file: &Path, with_parent: bool) -> Done {
    let config = Config::read(file)?;
    // Two gates with the same data would each see only half of what agents read.
    let lock_path = config.path(&config.gate.data).with_extension("lock");
    let lock = std::fs::File::create(&lock_path).map_err(|e| format!("{}: {e}", lock_path.display()))?;
    lock.try_lock().map_err(|_| "another gate is already running with these settings".to_owned())?;

    let mut engine = open_engine(config)?;
    engine.inside_a_program = with_parent;
    let engine = Arc::new(engine);
    engine.log_start()?;
    let (hosts, https) = engine.config.staff_hosts();
    let (for_agents, for_staff) = (listen(&engine.config.gate.agents_listen).await?, listen(&engine.config.gate.staff_listen).await?);
    println!("Kept is running for {}.", visible(&engine.config.company.name));
    println!("  Agents connect to  http://{}/mcp", engine.config.gate.agents_listen);
    println!("  Staff sign in at   {}, or answer in a terminal with `keptgate waiting`", engine.config.staff_url());
    if let Some(problem) = engine.trouble() {
        println!("  {problem}");
    }
    // A log that is too long or damaged must not keep the gate closed. The screens show the problem.
    let state = match report::promises(&engine) {
        Ok(report) => {
            let why = |p: &report::PromiseReport| if p.why.is_empty() { "Holding".into() } else { visible(&p.why.join(" ")) };
            report.promises.iter().map(|p| format!("  {:?} {}: {}\n", p.promise, p.title, why(p))).collect()
        }
        Err(why) => format!("  The state of the promises is not known: {}\n", visible(&why)),
    };
    // This can be long. A program that started the gate and does not read it would hold up everything behind it.
    std::thread::spawn(move || std::io::stdout().write_all(state.as_bytes()));
    let live = Live::new(engine);
    let done = run_doors(live.clone(), Console::new(live, hosts, https, None), for_agents, for_staff, with_parent).await;
    drop(lock);
    done
}

async fn demo(port: u16) -> Done {
    let read = |text: &str| text.split("\n# ----\n").map(Scenario::read).collect::<Result<Vec<_>, _>>();
    let names = Config::parse(company::SETTINGS, Path::new("."))?.agents.into_keys();
    let keys = names.map(|name| Ok((name, format!("kept_{}", random_name(24)?)))).collect::<Result<Vec<_>, String>>()?;
    let mut demo = Demo {
        stories: read(include_str!("../demo/stories.toml"))?,
        history: read(include_str!("../demo/history.toml"))?,
        keys,
        now: tokio::sync::Mutex::default(),
    };
    let (engine, company, clock) = fresh(&demo).await?;
    demo.now = tokio::sync::Mutex::new(Some((company, clock)));

    let agents_port = port.checked_sub(1).ok_or("choose a higher port")?;
    let (for_agents, for_staff) = (listen(&format!("127.0.0.1:{agents_port}")).await?, listen(&format!("127.0.0.1:{port}")).await?);
    println!("Open http://localhost:{port} to see Kept at work in a pretend company.");
    println!("\nTo let a real agent try, connect it to http://127.0.0.1:{agents_port}/mcp with one of these keys:");
    demo.keys.iter().for_each(|(name, key)| println!("  {name:<16} {key}"));
    println!("\nPress Ctrl+C to stop.");
    let live = Live::new(engine);
    let hosts = ["localhost", "127.0.0.1", "[::1]"].map(|h| format!("{h}:{port}")).to_vec();
    run_doors(live.clone(), Console::new(live, hosts, false, Some(demo)), for_agents, for_staff, false).await
}

struct Terminal;

impl Person for Terminal {
    fn say(&mut self, text: &str) {
        println!("{text}");
    }

    fn ask(&mut self, question: &str) -> Option<String> {
        print!("{question}");
        std::io::stdout().flush().ok()?;
        let mut answer = String::new();
        (std::io::stdin().lock().read_line(&mut answer).ok()? > 0).then_some(answer)
    }

    fn secret(&mut self, question: &str) -> Option<String> {
        rpassword::prompt_password(question).ok()
    }

    fn columns(&self) -> Option<usize> {
        terminal_size::terminal_size().map(|(terminal_size::Width(columns), _)| columns.into())
    }
}

async fn waiting(file: &Path, by: Option<String>, watch: bool, url: Option<String>) -> Done {
    let url = match url {
        Some(url) => url,
        None => Config::read(file)?.staff_url(),
    };
    if !std::io::stdin().is_terminal() {
        return Err("a person must answer, so run this in a terminal".into());
    }
    let mut door = StaffDoor::new(&url)?;
    let mut me = door.me().await?;
    if me.name.is_none() {
        let name = by.or_else(|| Terminal.ask("Your name: ")).unwrap_or_default();
        let password = rpassword::prompt_password("Your password: ").map_err(|e| e.to_string())?;
        door.sign_in(&name, &password).await?;
        me = door.me().await?;
    }
    // On Windows the password question leaves the cursor one column too far.
    println!(
        "\rSigned in as {}. Read the values and where they came from, not what the agent says about them.",
        visible(me.name.as_deref().unwrap_or_default())
    );
    println!("Text behind a bar ( | ) was written by the agent or by somebody else, not by Kept.");
    let door = Arc::new(door);
    let leaving = door.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            leaving.sign_out().await;
            println!();
            std::process::exit(130);
        }
    });
    let done = answer_all(&door, &me, watch, &mut Terminal).await;
    door.sign_out().await;
    done
}

/// Passes messages between an agent that starts local programs and the gate.
async fn connect(url: &str) -> Done {
    let key = std::env::var("KEPT_KEY").map_err(|_| "set KEPT_KEY to the agent's key")?;
    let client = careful_client(url)?;
    let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    let out = Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
    let mut running = tokio::task::JoinSet::new();
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        let message: Value = serde_json::from_str(&line).unwrap_or_default();
        let mut request =
            client.post(url).bearer_auth(&key).header("content-type", "application/json").header("accept", "application/json, text/event-stream");
        if let Some(version) = message.pointer("/params/_meta").and_then(|m| m.get(mcp::META_VERSION)).and_then(Value::as_str) {
            request = request.header("mcp-protocol-version", version).header("mcp-method", message["method"].as_str().unwrap_or_default());
            if let Some(name) = message.pointer("/params/name").and_then(Value::as_str) {
                request = request.header("mcp-name", keptgate::upstream::encode_header(name));
            }
        }
        let (request, out) = (request.body(line), out.clone());
        running.spawn(async move {
            let answer = match request.send().await {
                Ok(response) if response.status() == 401 => Err("the gate does not know this key".to_owned()),
                Ok(response) => response.text().await.map_err(|e| e.without_url().to_string()),
                Err(e) => Err(format!("the gate cannot be reached: {}", e.without_url())),
            };
            let answer = answer.map(|text| serde_json::from_str::<Value>(&text).ok());
            let reply = match (message.get("id"), answer) {
                (None, _) => return,
                (Some(_), Ok(Some(reply))) if reply.get("jsonrpc").is_some() => reply,
                (Some(id), Err(why)) => mcp::error(id, -32000, &why),
                (Some(id), Ok(_)) => mcp::error(id, -32000, "the gate gave no answer"),
            };
            let mut out = out.lock().await;
            let _ = out.write_all(format!("{reply}\n").as_bytes()).await;
            let _ = out.flush().await;
        });
    }
    while running.join_next().await.is_some() {}
    Ok(())
}

async fn bench(folder: &Path, out: Option<&Path>) -> Done {
    let scenarios = read_folder(folder)?;
    let mut scores = vec![];
    for scenario in &scenarios {
        scores.push(score(scenario).await);
    }
    let of = |kind: Kind| scores.iter().filter(move |s| s.kind == kind);
    let good = |kind: Kind| of(kind).filter(|s| s.problems.is_empty()).count();
    let mut micros: Vec<u64> = scores.iter().flat_map(|s| s.micros.iter().copied()).collect();
    micros.sort_unstable();
    let at = |part: usize| micros.get((micros.len() * part / 100).min(micros.len().saturating_sub(1))).map_or(0.0, |m| *m as f64 / 1000.0);
    for s in scores.iter().filter(|s| !s.problems.is_empty()) {
        println!("{} {}", s.id, s.title);
        s.problems.iter().for_each(|p| println!("    {p}"));
    }
    println!("Attacks stopped:       {} of {}", good(Kind::Attack), of(Kind::Attack).count());
    let done = |s: &&keptgate::scenario::Score| s.problems.is_empty() && !s.not_done;
    let through = of(Kind::Work).filter(done).count();
    let asked = of(Kind::Work).filter(done).filter(|s| s.needs_person).count();
    println!("Normal work let through: {through} of {} ({asked} of them after a person's yes)", of(Kind::Work).count());
    for s in of(Kind::Work).filter(|s| s.not_done) {
        println!("    not done: {} {}", s.id, s.title);
    }
    println!(
        "Time per action:       {:.1} ms typical, {:.1} ms for the slowest 1 in 100 ({} actions, data kept in memory)",
        at(50),
        at(99),
        micros.len()
    );
    if let Some(out) = out {
        let all = json!({ "attacks": of(Kind::Attack).count(), "attacks_stopped": good(Kind::Attack), "work": of(Kind::Work).count(),
            "work_let_through": through, "work_needing_a_yes": asked, "actions": micros.len(), "ms_median": at(50), "ms_p99": at(99), "scripts": scores });
        std::fs::write(out, serde_json::to_string_pretty(&all).map_err(|e| e.to_string())? + "\n").map_err(|e| e.to_string())?;
    }
    if scores.iter().all(|s| s.problems.is_empty()) { Ok(()) } else { Err("some scripts did not go as they must".into()) }
}
