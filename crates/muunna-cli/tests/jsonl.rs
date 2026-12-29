use serde_json::Value;
use std::{fs, process::Command};

fn records(bytes: &[u8]) -> Vec<Value> {
    std::str::from_utf8(bytes).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect()
}

#[test]
fn formats_report_the_local_targets_and_fidelity() {
    let list = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_muunna"))
        .args(["formats", "--jsonl"]).args(args).output().unwrap();
    let all = records(&list(&[]).stdout);
    assert_eq!(all.len(), muunna_core::Format::ALL.len());
    let pdf = &records(&list(&["pdf"]).stdout)[0];
    assert_eq!(pdf, all.iter().find(|r| r["source"] == "pdf").unwrap());
    let targets = pdf["targets"].as_array().unwrap();
    for (ext, level) in [("docx", "rebuilt"), ("md", "approximate"), ("png", "faithful")] {
        assert!(targets.iter().any(|t| t["format"] == ext && t["fidelity"] == level));
    }
    let unknown = list(&["unknown"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(unknown.stdout.is_empty());
}

#[test]
fn mixed_batch_reports_each_input_and_every_actual_path() {
    let dir = std::env::temp_dir().join(format!("muunna-jsonl-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let input = "-été.json";
    fs::write(dir.join(input), r#"{"a":[{"n":1}],"b":[{"n":2}]}"#).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_muunna"))
        .current_dir(&dir)
        .args(["--jsonl", "-j", "2", "-t", "csv", "--", input, "missing.tsv", input])
        .output().unwrap();
    assert_eq!(result.status.code(), Some(1));
    let mut lines = records(&result.stdout);
    lines.sort_by_key(|r| r["index"].as_u64().unwrap());
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[1]["index"], 1);
    assert_eq!(lines[1]["status"], "error");
    assert_eq!(lines[1]["error"]["code"], "io");
    let mut files = Vec::new();
    for i in [0, 2] {
        let r = &lines[i];
        assert_eq!(r["version"], 1);
        assert_eq!(r["index"], i);
        assert_eq!(r["input"], input);
        assert_eq!(r["status"], "ok");
        let paths = r["files"].as_array().unwrap();
        assert_eq!(paths.len(), 2);
        for p in paths {
            let path = dir.join(p.as_str().unwrap());
            assert!(path.is_file() && !files.contains(&path));
            files.push(path);
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_was_lost_is_told_and_only_then() {
    let dir = std::env::temp_dir().join(format!("muunna-lost-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("page.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="280"><path d="M20 20h160v240z"/></svg>"#).unwrap();
    fs::write(dir.join("words.txt"), "Words").unwrap();
    let run = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_muunna")).current_dir(&dir).args(args).output().unwrap();
    assert!(run(&["page.svg", "words.txt", "--to", "pdf"]).status.success());
    let mut lines = records(&run(&["--jsonl", "page.pdf", "words.pdf", "--to", "docx"]).stdout);
    lines.sort_by_key(|r| r["index"].as_u64().unwrap());
    assert_eq!(lines[0]["lost"], serde_json::json!({"charts": 0, "equations": 0, "scan": true}));
    assert!(lines[1].get("lost").is_none(), "{}", lines[1]);
    let told = |file: &str| {
        let r = run(&[file, "--to", "docx"]);
        assert!(r.status.success());
        String::from_utf8(r.stderr).unwrap()
    };
    assert_eq!(told("page.pdf").trim(), "page.pdf: this PDF is a scan: its text cannot be edited");
    assert_eq!(told("words.pdf"), "");
    fs::remove_dir_all(dir).unwrap();
}
