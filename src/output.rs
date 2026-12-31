use crate::{Command, theme::Theme};
use crossterm::style::Stylize;
use ratatui::prelude::IntoCrossterm;
use serde_json::Value;

pub fn label(command: &Command) -> &'static str {
    match command {
        Command::Inspect { .. } => "Inspect",
        Command::Stats { .. } => "Stats",
        Command::Profile { .. } => "Profile",
        Command::Logs { .. } => "Logs",
        Command::Cancel { .. } | Command::Retry { .. } => "Worker",
        Command::Board { .. } => "Tasks",
        Command::Runs { .. } => "Runs",
        Command::History { .. } => "History",
        Command::Inbox { .. } => "Inbox",
        Command::Recall { .. } => "Matches",
        _ => "jobctl",
    }
}

// Worker output may contain terminal control sequences. Never replay those on a TTY.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

pub fn field(row: &Value, key: &str) -> String {
    match &row[key] {
        Value::String(s) => clean(s).split_whitespace().collect::<Vec<_>>().join(" "),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub fn log_line(row: &Value) -> String {
    format!(
        "{}  #{}  turn {}  {}  {}",
        row["at_ms"],
        row["task_id"],
        row["attempt"],
        field(row, "backend"),
        field(row, "phase")
    )
}

pub fn print(label: &str, reply: &Value, theme: Theme) {
    if label == "Logs" {
        for row in reply.as_array().unwrap() {
            println!("{}", log_line(row))
        }
        return;
    }
    if matches!(label, "Stats" | "Inspect" | "Profile") {
        println!("{}", serde_json::to_string_pretty(reply).unwrap());
        return;
    }
    if label == "Worker" {
        println!("#{}  {}", reply["task_id"], field(reply, "phase"));
        return;
    }
    let color =
        std::env::var_os("NO_COLOR").is_none() && std::env::var("TERM").as_deref() != Ok("dumb");
    let accent = |s: String| {
        if color {
            s.with(theme.accent.into_crossterm()).bold().to_string()
        } else {
            s
        }
    };
    if let Some(rows) = reply.as_array() {
        println!("{}  {}", accent(label.into()), rows.len());
        for row in rows {
            let get = |key| field(row, key);
            let task = get("task_id");
            let event = get("event_id");
            let id = accent(if event.is_empty() {
                format!("#{task}")
            } else {
                format!("E{event}")
            });
            if row.get("phase").is_some() {
                println!(
                    "  {id}  {:<10} {}  {}  {}\n      {}  {}\n      {}",
                    get("phase"),
                    get("backend"),
                    get("model"),
                    get("branch"),
                    get("base"),
                    get("session"),
                    get("worktree")
                );
            } else if row.get("state").is_some() {
                println!(
                    "  {id}  {:<10} {} / {}  ·  {}",
                    get("state"),
                    get("project"),
                    get("title"),
                    get("worker")
                );
            } else {
                let task = if task.is_empty() {
                    String::new()
                } else {
                    format!("  #{task}")
                };
                let body = if row.get("preview").is_some() {
                    get("preview")
                } else {
                    get("snippet")
                };
                println!(
                    "  {id}{task}  {}  {}  {}\n      {body}",
                    get("kind"),
                    get("sender"),
                    get("title")
                );
            }
        }
    } else if let Some(status) = reply["status"].as_str() {
        println!("Daemon {}", accent(clean(status)));
        if let Some(pid) = reply["pid"].as_u64() {
            println!("PID {pid}  ·  jobctl {}", field(reply, "version"));
            if reply["max_workers"].is_number() {
                println!(
                    "Workers {}/{} active  ·  {}/{} queued",
                    reply["active"], reply["max_workers"], reply["queued"], reply["max_queue"]
                );
            }
        }
    } else if let Some(body) = reply["body"].as_str() {
        println!(
            "{}  {} → {}  {}\n\n{}",
            accent(format!("E{}  #{}", reply["event_id"], reply["task_id"])),
            field(reply, "sender"),
            field(reply, "recipient"),
            field(reply, "kind"),
            clean(body)
        );
    } else if let Some(id) = reply.get("acknowledged") {
        println!("{}  Event {id} acknowledged", accent("✓".into()));
    } else {
        let status = if reply.get("phase").is_some() {
            "phase"
        } else {
            "kind"
        };
        println!(
            "{}  {}  ·  E{}",
            accent(format!("#{}", reply["task_id"])),
            field(reply, status),
            reply["event_id"]
        );
        if reply.get("worktree").is_some() {
            println!(
                "    {}  {}  {}",
                field(reply, "backend"),
                field(reply, "branch"),
                field(reply, "worktree")
            );
        }
    }
}
