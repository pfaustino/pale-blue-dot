use clap::{Parser, Subcommand};
use pale_blue_dot_rs::bench::run_bench;
use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::gpu::{ensure_gpu, gpu_summary_line};
use pale_blue_dot_rs::http;
use pale_blue_dot_rs::lock::{LockError, RunnerLock};
use pale_blue_dot_rs::paths::resolve_data_dir;
use pale_blue_dot_rs::update::{apply_update, UpdateController};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "pale-blue-dot-rs", about = "Pale Blue Dot native runner")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Continuous runner with stay-on-cause scheduling and the local dashboard API.
    Run {
        #[arg(long, default_value_t = 4180)]
        port: u16,
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
    },
    /// Head-to-head multi-threaded CPU vs persistent wgpu GPU benchmark.
    Bench,
    /// Verify a downloaded installer and apply it after the desktop app exits.
    ApplyUpdate {
        #[arg(long)]
        installer: PathBuf,
        #[arg(long)]
        sha256: String,
        #[arg(long, default_value = "")]
        commit: String,
        #[arg(long)]
        install_dir: PathBuf,
        #[arg(long)]
        relaunch: PathBuf,
        #[arg(long)]
        runner_pid: Option<u32>,
        #[arg(long)]
        desktop_pid: Option<u32>,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Bench => {
            let data_dir = resolve_data_dir();
            std::fs::create_dir_all(&data_dir)?;
            run_bench(&data_dir)?;
        }
        Commands::ApplyUpdate {
            installer,
            sha256,
            commit,
            install_dir,
            relaunch,
            runner_pid,
            desktop_pid,
            data_dir,
        } => {
            if let Some(dir) = data_dir {
                std::env::set_var("PBD_DATA_DIR", dir);
            }
            apply_update(
                &installer,
                &sha256,
                &commit,
                &install_dir,
                &relaunch,
                runner_pid,
                desktop_pid,
            )?;
        }
        Commands::Run { port, host } => {
            if pale_blue_dot_rs::windows_launch::relaunch_if_redirection_guard_enforced() {
                return Ok(());
            }
            let data_dir = resolve_data_dir();
            std::fs::create_dir_all(&data_dir)?;
            let lock = match RunnerLock::acquire(&data_dir, port) {
                Ok(lock) => lock,
                Err(LockError::Locked { pid, port }) => {
                    println!("Pale Blue Dot Runner is already running (PID {pid}). Opening http://localhost:{port}.");
                    return Ok(());
                }
                Err(err) => return Err(err.into()),
            };
            ensure_gpu();
            pale_blue_dot_rs::power::start_background();
            let coordinator = Coordinator::new(data_dir.clone())?;
            let tick = coordinator.clone();
            std::thread::spawn(move || loop {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick.tick()));
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => eprintln!("tick error: {err}"),
                    Err(_) => eprintln!("tick panicked; continuing"),
                }
                std::thread::sleep(Duration::from_millis(250));
            });
            let quorum = coordinator.clone();
            std::thread::spawn(move || loop {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| quorum.refresh_quorum()));
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => eprintln!("quorum error: {err}"),
                    Err(_) => eprintln!("quorum panicked; continuing"),
                }
                std::thread::sleep(Duration::from_millis(1500));
            });
            let heartbeat = coordinator.clone();
            std::thread::spawn(move || loop {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| heartbeat.heartbeat_tick()));
                if result.is_err() {
                    eprintln!("heartbeat panicked; continuing");
                }
                std::thread::sleep(Duration::from_secs(15));
            });
            let backfill = coordinator.clone();
            std::thread::spawn(move || loop {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    backfill.backfill_results()
                }));
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => eprintln!("result backfill error: {err}"),
                    Err(_) => eprintln!("result backfill panicked; continuing"),
                }
                std::thread::sleep(Duration::from_secs(1));
            });
            std::thread::spawn(|| loop {
                pale_blue_dot_rs::progress::pulse();
                std::thread::sleep(Duration::from_millis(250));
            });
            let updater = UpdateController::new(data_dir.clone(), coordinator.clone());
            updater.spawn_background();
            println!("Pale Blue Dot Runner (Rust)");
            println!("{}", gpu_summary_line());
            println!("Dashboard: http://localhost:{port}");
            println!("Data:      {}", data_dir.display());
            let result = http::serve_with_updater(coordinator, updater, &host, port).await;
            pale_blue_dot_rs::power::shutdown();
            drop(lock);
            result?;
        }
    }
    Ok(())
}
