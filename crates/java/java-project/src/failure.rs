//! The line of the output of a failed build that names its cause. The console of the Run
//! window shows it once, right after the exit code, so the reason is visible without
//! scrolling through the whole log of the tool.

/// The line of `output` that says why the build failed: the goal that broke in a Maven
/// build, the exception Gradle lists after its `What went wrong` header. `None` when the
/// output carries no such line.
pub fn reason(output: &str) -> Option<String> {
    maven_reason(output).or_else(|| gradle_reason(output))
}

/// The first `[ERROR]` line about a goal that did not run, or else the first `[ERROR]`
/// line at all. Maven writes the summary of a failed build with this prefix.
fn maven_reason(output: &str) -> Option<String> {
    let mut first = None;
    for line in output.lines() {
        let line = line.trim();
        let Some(text) = line.strip_prefix("[ERROR]") else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        if text.trim_start().starts_with("Failed to execute goal") {
            return Some(line.to_owned());
        }
        first.get_or_insert_with(|| line.to_owned());
    }
    first
}

/// The first line after Gradle's `What went wrong` header: what the failed task or the
/// configuration says.
fn gradle_reason(output: &str) -> Option<String> {
    let mut lines = output.lines();
    lines.find(|line| line.trim() == "* What went wrong:")?;
    lines
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::reason;

    /// The tail of a Maven build that the format plugin stopped, as the console shows it.
    const MAVEN: &str = "\
[INFO] Scanning for projects...
[INFO] --- spring-javaformat-maven-plugin:0.0.47:validate (default) @ petclinic ---
[ERROR] Failed to execute goal io.spring.javaformat:spring-javaformat-maven-plugin:0.0.47:validate \
(default) on project petclinic: Formatting violations found in the following files:
[ERROR]  * src/test/java/demo/VetTests.java
[ERROR] Run 'mvn spring-javaformat:apply' to fix these violations.
[INFO] ------------------------------------------------------------------------
[INFO] BUILD FAILURE
[INFO] ------------------------------------------------------------------------
[ERROR] 
[ERROR] Re-run Maven using the -X switch to enable full debug logging.
";

    #[test]
    fn the_goal_that_failed_names_the_reason() {
        assert_eq!(
            reason(MAVEN).as_deref(),
            Some(
                "[ERROR] Failed to execute goal io.spring.javaformat:\
                 spring-javaformat-maven-plugin:0.0.47:validate (default) on project petclinic: \
                 Formatting violations found in the following files:"
            )
        );
    }

    #[test]
    fn a_build_without_the_goal_summary_keeps_its_first_error() {
        let output = "\
[INFO] Building demo
[ERROR] COMPILATION ERROR :
[ERROR] /src/App.java:[3,1] cannot find symbol
";

        assert_eq!(
            reason(output).as_deref(),
            Some("[ERROR] COMPILATION ERROR :")
        );
    }

    #[test]
    fn a_gradle_build_names_the_line_after_the_header() {
        let output = "\
FAILURE: Build failed with an exception.

* What went wrong:
Execution failed for task ':checkFormatMain'.
> Formatting violations found in the following files:

* Try:
Run with --stacktrace option to get the stack trace.
";

        assert_eq!(
            reason(output).as_deref(),
            Some("Execution failed for task ':checkFormatMain'.")
        );
    }

    #[test]
    fn an_output_without_a_cause_gives_none() {
        assert_eq!(reason(""), None);
        assert_eq!(reason("[INFO] BUILD SUCCESS"), None);
        assert_eq!(reason("* Try:\nRun with --stacktrace"), None);
    }
}
