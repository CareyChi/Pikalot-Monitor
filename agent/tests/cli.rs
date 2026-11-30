use std::process::Command;

#[test]
fn version_flag_outputs_single_line_and_exits_zero() {
    let output = Command::new(env!("CARGO_BIN_EXE_pikalot-agent"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let expected = format!("{}\n", pikalot_agent::version_line());
    assert_eq!(stdout.replace("\r\n", "\n"), expected);
}
