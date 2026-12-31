use crate::{Command, theme::Theme};
use crossterm::style::Stylize;
use ratatui::prelude::IntoCrossterm;
use serde_json::Value;

pub fn label(command: &Command) -> &'static str {
    match command {
        Command::Inspect { .. } => "Inspect",
        Command::Stats { .. } => "Stats",
        Command::Profile { .. } => "Profile",
        Command::Events { .. } => "Logs",
        Command::Logs { .. } => "Logs",
        Command::Cancel { .. } | Command::Retry { .. } => "Worker",
        Command::Board { .. } => "Tasks",
        Command::Waiting { .. } => "Waiting",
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
    if row.get("kind").is_some() {
        return format!(
            "{}  {}  {} #{}  {}",
            row["id"],
            row["at_ms"],
            field(row, "project"),
            row["task_id"],
            field(row, "kind")
        );
    }
    format!(
        "{}  #{}  turn {}  {}  {}",
        row["at_ms"],
        row["task_id"],
        row["attempt"],
        field(row, "backend"),
        field(row, "phase")
    )
}

fn value(row: &Value, key: &str) -> String {
    if row[key].is_null() {
        "–".into()
    } else {
        field(row, key)
    }
}

fn report(label: &str, data: &Value) {
    if label == "Inspect" {
        let get = |key: &str| value(data, key);
        let status = if data["stalled"] == true {
            " · quiet"
        } else if data["cancel_requested"] == 1 && data["state"] == "running" {
            " · cancelling"
        } else {
            ""
        };
        println!(
            "#{}  {}  ·  {} / {}{}",
            data["task_id"],
            get("title"),
            get("state"),
            get("phase"),
            status
        );
        println!("{}  {} → {}", get("project"), get("lead"), get("worker"));
        if let Some(ids) = data["waiting_on"].as_str() {
            println!("Waiting for {ids} on {}", get("target"));
            for parent in data["dependencies"].as_array().into_iter().flatten() {
                println!(
                    "  #{}  {}  {}",
                    parent["task_id"],
                    field(parent, "state"),
                    field(parent, "title")
                );
            }
        }
        if data["max_retries"].is_number() {
            println!(
                "Automatic repairs {}/{}",
                get("repairs"),
                get("max_retries")
            );
        }
        if data["phase"].is_null() {
            return;
        }
        println!(
            "{}  {}  {}\n{}  {}\n{}",
            get("backend"),
            get("model"),
            get("session"),
            get("branch"),
            get("base"),
            get("worktree")
        );
        println!(
            "Turn    Outcome      Queue ms   Run ms   First ms   Tools   Input   Output   USD"
        );
        for row in data["attempts"].as_array().into_iter().flatten() {
            if row["check_status"].is_string() {
                println!(
                    "Checks {} {}",
                    field(row, "check_status"),
                    field(row, "check_commit")
                );
            }
            let v = |key: &str| value(row, key);
            println!(
                "{:<7} {:<12} {:>8} {:>8} {:>10} {:>7} {:>7} {:>8}   {}",
                v("id"),
                v("outcome"),
                v("queue_ms"),
                v("duration_ms"),
                v("first_response_ms"),
                v("observed_tools"),
                v("input_tokens"),
                v("output_tokens"),
                v("cost_usd")
            );
        }
    } else if label == "Stats" {
        let rows = data.as_array().unwrap();
        println!("Worker statistics  ·  {} groups", rows.len());
        for row in rows {
            let v = |key: &str| value(row, key);
            let group = if row.get("project").is_some() {
                v("project")
            } else {
                format!("{} {}", v("backend"), field(row, "model"))
            };
            println!(
                "{group}   {} turns · {} submitted · {} failed · {} cancelled · {} blocked · {} pending",
                v("attempts"),
                v("submitted"),
                v("failed"),
                v("cancelled"),
                v("blocked"),
                v("pending")
            );
            println!(
                "  {} tasks · {} approved · {} revisions · agent {} ms · human wait {} ms · USD/approval {}",
                v("tasks"),
                v("approved"),
                v("revisions"),
                v("agent_ms"),
                v("human_wait_ms"),
                v("cost_per_approval_usd")
            );
            println!(
                "  mean first response {} ms · {} observed tool completions",
                v("avg_first_response_ms"),
                v("observed_tools")
            );
            println!(
                "  mean queue {} ms · run {} ms · {} in / {} out · USD {} ({} priced)",
                v("avg_queue_ms"),
                v("avg_duration_ms"),
                v("input_tokens"),
                v("output_tokens"),
                v("cost_usd"),
                v("priced_attempts")
            );
        }
    } else if let Some(rows) = data.as_array() {
        println!("Profiles  ·  {}", rows.len());
        for row in rows {
            println!(
                "  {:<20} {:<10} {}",
                field(row, "name"),
                field(row, "backend"),
                value(row, "model")
            );
        }
    } else if data["removed"].is_string() {
        println!("Removed {}", field(data, "removed"))
    } else {
        println!("Saved {}", field(data, "name"))
    }
}

pub fn print(label: &str, reply: &Value, theme: Theme) {
    if label == "Logs" {
        for row in reply.as_array().unwrap() {
            println!("{}", log_line(row))
        }
        return;
    }
    if matches!(label, "Stats" | "Inspect" | "Profile") {
        report(label, reply);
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
                    if let Some(ids) = row["waiting_on"].as_str() {
                        format!("waiting for {ids}")
                    } else {
                        get("state")
                    },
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
        if reply["phase"] == "waiting" {
            println!(
                "    After {} on {} · jobctl advance {}",
                reply["after"],
                field(reply, "target"),
                reply["task_id"]
            );
        }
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
