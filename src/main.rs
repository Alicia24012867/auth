//! The program: the service itself, and commands for the server's shell.

use std::{process::ExitCode, time::Duration};

use anyhow::{Context, Result, bail};
use auth::{
    Service,
    config::Config,
    db::{self, Db, HOUR},
    events::{self, Note},
    links,
    people::{self, Person},
    web, when,
};
use tokio::{
    net::{TcpListener, TcpStream},
    signal::unix::{SignalKind, signal},
};

const USAGE: &str = "usage: auth <command>

  serve                     run the service (without a command as well)
  health                    ask the running service how it is
  bootstrap --name <name>   make the first administrator, with a link to come in by
  link [<name or id>]       a new link, for the only administrator if no one is named
  people                    list everyone";

fn main() -> ExitCode {
    // What the service writes is its own: the database and the keys.
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words.as_slice() {
        [] | ["serve"] => serve(),
        ["health"] => health(),
        ["bootstrap", "--name", name] => bootstrap(name.trim()),
        // Its name in the first version.
        ["link" | "setup-link", who @ ..] => link(&who.join(" ")),
        ["people"] => list(),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if let Err(error) = done {
        eprintln!("auth: {error:#}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[tokio::main]
async fn serve() -> Result<()> {
    let auth = Service::new(Config::from_env()?)?;
    let port = auth.config.port;
    let listener = match TcpListener::bind(("::", port)).await {
        Ok(listener) => listener,
        // Where there is no IPv6.
        Err(_) => TcpListener::bind(("0.0.0.0", port))
            .await
            .with_context(|| format!("can't listen on port {port}"))?,
    };
    println!("auth: {}, listening on {port}", auth.config.issuer);
    let sweeping = auth.clone();
    tokio::spawn(async move {
        let mut hours = tokio::time::interval(Duration::from_secs(3600));
        loop {
            hours.tick().await;
            if let Err(error) = sweeping.db.with(db::sweep) {
                eprintln!("error: cleaning up: {error:#}");
            }
        }
    });
    web::serve(auth, listener, stopped()?).await
}

/// Ends once the service is asked to stop.
fn stopped() -> Result<impl Future<Output = ()>> {
    let (mut term, mut int) = (signal(SignalKind::terminate())?, signal(SignalKind::interrupt())?);
    Ok(async move {
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
    })
}

/// For the container's health check, in an image that holds this program alone.
#[tokio::main(flavor = "current_thread")]
async fn health() -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let port = Config::from_env()?.port;
    let ask = async {
        let mut service = TcpStream::connect(("127.0.0.1", port)).await?;
        service
            .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await?;
        let mut answer = String::new();
        service.read_to_string(&mut answer).await?;
        Ok::<_, std::io::Error>(answer)
    };
    let answer = tokio::time::timeout(Duration::from_secs(3), ask).await??;
    if !answer.starts_with("HTTP/1.1 200") {
        bail!("it answered {}", answer.lines().next().unwrap_or("nothing"));
    }
    Ok(())
}

/// Prints a link that is good for an hour.
fn print_link(config: &Config, db: &Db, person: &Person) -> Result<()> {
    let (path, expires_at) = db.change(|db| {
        let detail = Some("from the server’s shell");
        let note = Note { person: Some(&person.id), detail, ..Note::default() };
        events::log(db, "link-created", &note)?;
        links::create(db, &person.id, HOUR)
    })?;
    println!("For {}, to save a passkey or set a password:", person.name);
    println!("  {}", config.url(&path));
    println!("It works once, until {}.", when::time(expires_at));
    Ok(())
}

fn bootstrap(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("bootstrap needs --name <name>, the name others see");
    }
    let config = Config::from_env()?;
    let db = Db::open(&config.data)?;
    if db.with(people::list)?.iter().any(Person::is_admin) {
        bail!("there is an administrator already; for a new link, use: auth link");
    }
    let person = db.change(|db| people::create(db, name, &["admin".into()]))?;
    print_link(&config, &db, &person)
}

fn link(who: &str) -> Result<()> {
    let config = Config::from_env()?;
    let db = Db::open(&config.data)?;
    let mut people = db.with(people::list)?;
    people.retain(|person| {
        if who.is_empty() { person.is_admin() } else { person.id == who || person.name == who }
    });
    let [person] = people.as_slice() else {
        bail!(
            "{} fit; see: auth people",
            if people.is_empty() { "none" } else { "several people" }
        );
    };
    if person.disabled_at.is_some() {
        bail!("{} is turned off", person.name);
    }
    print_link(&config, &db, person)
}

fn list() -> Result<()> {
    let config = Config::from_env()?;
    for person in Db::open(&config.data)?.with(people::list)? {
        let off = if person.disabled_at.is_some() { " (off)" } else { "" };
        println!("{}  {}{off}  {}", person.id, person.name, person.groups.join(", "));
    }
    Ok(())
}
