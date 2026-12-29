use touchdown_brain::is_jvm_check;

// The core asks this about its check command: both `agent.rs` and `referee.rs` use it to tell
// that a Java or Kotlin project with no tests ran nothing.
#[test]
fn recognises_gradle_and_maven_checks() {
    for line in [
        "./gradlew test",
        "mvn -q test",
        "mvn -fae -q test",
        "./mvnw -q test",
        "sh ./gradlew test",
        "sh ./mvnw -q test",
    ] {
        assert!(is_jvm_check(line), "{line}");
    }
    for line in ["cargo test", "npm test", "make test", "echo mvn -q test", "cd a && mvn -q test"] {
        assert!(!is_jvm_check(line), "{line}");
    }
}
