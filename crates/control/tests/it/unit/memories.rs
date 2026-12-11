use mycelium_control::test_support::memories::programs_in;

#[test]
fn the_hosts_of_a_command_are_its_addresses_not_its_files() {
    assert_eq!(mycelium_control::test_support::memories::hosts_in("ssh deploy@atlas.example.com 'cat config.toml' && curl -s https://orion.example.org:8443/healthz"), ["atlas.example.com", "orion.example.org"]);
    assert!(mycelium_control::test_support::memories::hosts_in("cat ./notes.md /etc/hosts.allow").is_empty());
}

#[test]
fn the_programs_of_a_command_skip_assignments_wrappers_paths_and_builtins() {
    assert_eq!(programs_in("PATH=/run/wrappers/bin:$PATH op read op://infra/kube"), ["op"]);
    assert_eq!(programs_in("cd /srv && sudo /usr/bin/kubectl get pods | grep web"), ["kubectl"]);
    assert_eq!(programs_in("heavy mise exec -- cargo test"), ["mise"]);
    assert!(programs_in("echo done").is_empty());
    assert_eq!(programs_in("gh auth status 2>&1 | grep -vi token"), ["gh"]);
    assert_eq!(programs_in("cat > /tmp/run.sh <<'EOF'\nGet-Process mycelium | Format-Table\nEOF\nchmod +x /tmp/run.sh; timeout 120 ssh atlas.example.com"), ["chmod", "ssh"]);
    assert_eq!(programs_in(r#"grep -nE "TargetFormat|macOS|Darwin" build.gradle.kts | head -20; op read 'op://a|b'"#), ["op"]);
}
