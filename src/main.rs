#![forbid(unsafe_code)]
use bmaptool_win::{
    Error, Result, disks,
    job::{self, Event, Request, Target},
};
use clap::{Parser, Subcommand};
use std::{path::PathBuf, sync::atomic::AtomicBool};

#[derive(Parser)]
#[command(version, about = "Verified bmap v2.0 writer (file or USB/SD disk)")]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}
#[derive(Subcommand)]
enum Command {
    List,
    Copy {
        #[arg(long, conflicts_with = "nobmap")]
        bmap: Option<PathBuf>,
        #[arg(long)]
        nobmap: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long, conflicts_with = "no_readback")]
        verify: bool,
        #[arg(long)]
        no_readback: bool,
        /// Required to overwrite a physical disk (\\.\PhysicalDriveN).
        #[arg(long)]
        erase_disk: bool,
        image: PathBuf,
        destination: PathBuf,
    },
}

fn run() -> Result<()> {
    let Command::Copy {
        bmap,
        nobmap,
        dry_run,
        no_readback,
        verify: _,
        erase_disk,
        image,
        destination,
    } = Cli::parse().cmd
    else {
        for d in disks::inventory()? {
            println!("{}", d.line());
        }
        return Ok(());
    };
    let target = match disks::number(&destination) {
        Some(n) => {
            if !dry_run && !erase_disk {
                return Err(Error(4, "physical disk writes require --erase-disk".into()));
            }
            Target::Disk(disks::find(n)?)
        }
        None => Target::File(destination),
    };
    let req = Request {
        image,
        bmap,
        nobmap,
        target,
        dry_run,
        readback: !no_readback,
    };
    job::run(&req, &AtomicBool::new(false), |e| match e {
        Event::Log(_, m) => println!("{m}"),
        Event::Phase { name, total } => println!("{name}: {total} bytes"),
        Event::Consistent(n) => println!("consistent: all {n} ranges match the bmap"),
        Event::Mismatch(s) => println!("mismatch: {} ranges differ from the bmap", s.len()),
        Event::Advance(_) => {}
    })
}

fn main() {
    if let Err(Error(code, msg)) = run() {
        eprintln!("error: {msg}");
        std::process::exit(code);
    }
}
