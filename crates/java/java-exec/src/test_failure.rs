//! What the output of a test build says when the build ended before the test JVM announced
//! its debug port: no test of the request ran, or the code did not compile.

use runner::StartFailure;

/// Surefire, the Maven test runner, says the first when no test ran and the second when a
/// `-Dtest` pattern matched nothing; older and newer versions print one or the other.
const SUREFIRE_NONE: [&str; 2] = ["No tests were executed", "No tests matching pattern"];
/// Gradle says this when no test matched a `--tests` filter.
const GRADLE_NONE: &str = "No tests found";

/// The verdict on the output of a test build that ended before its debug port was
/// announced. `None` when the output names neither failure.
pub fn classify(output: &str) -> Option<StartFailure> {
    if output.lines().any(names_no_tests) {
        return Some(StartFailure::NoTests);
    }
    compile_error(output).map(StartFailure::CompileError)
}

fn names_no_tests(line: &str) -> bool {
    line.contains(GRADLE_NONE) || SUREFIRE_NONE.iter().any(|words| line.contains(*words))
}

/// The first line of a compiler error. javac prints `Owner.java:12: error: ...`, and Maven
/// prints `[ERROR] /path/Owner.java:[12,5] ...`; a warning at a position is not an error.
fn compile_error(output: &str) -> Option<String> {
    output.lines().map(str::trim).find_map(|line| {
        if let Some(rest) = line.strip_prefix("[ERROR]") {
            let rest = rest.trim();
            return rest.contains(".java:[").then(|| rest.to_owned());
        }
        (line.contains(".java:") && line.contains(": error:")).then(|| line.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surefire_names_a_run_without_tests() {
        let output = "[WARNING] No tests were executed!  (Set -DfailIfNoTests=false to ignore this error.)\n";

        assert_eq!(classify(output), Some(StartFailure::NoTests));
    }

    #[test]
    fn surefire_names_a_pattern_that_matched_nothing() {
        let output = "[WARNING] No tests matching pattern \"namesAreCollected\" were executed!\n";

        assert_eq!(classify(output), Some(StartFailure::NoTests));
    }

    #[test]
    fn gradle_names_a_filter_that_matched_nothing() {
        let output = "No tests found for given includes: [OwnerNamesTest.namesAreCollected](--tests filter)\n";

        assert_eq!(classify(output), Some(StartFailure::NoTests));
    }

    #[test]
    fn a_javac_error_is_the_first_compile_line() {
        let output = "> Task :compileTestJava FAILED\n/w/OwnerNamesTest.java:12: error: cannot find symbol\n1 error\n";

        assert_eq!(
            classify(output),
            Some(StartFailure::CompileError(
                "/w/OwnerNamesTest.java:12: error: cannot find symbol".to_owned()
            ))
        );
    }

    #[test]
    fn a_maven_error_loses_its_prefix() {
        let output = "[INFO] Compiling 3 source files\n[ERROR] COMPILATION ERROR :\n[ERROR] /w/OwnerNamesTest.java:[12,5] cannot find symbol\n";

        assert_eq!(
            classify(output),
            Some(StartFailure::CompileError(
                "/w/OwnerNamesTest.java:[12,5] cannot find symbol".to_owned()
            ))
        );
    }

    #[test]
    fn a_warning_at_a_position_is_not_a_failure() {
        let output = "[WARNING] /w/Owner.java:[3,8] unchecked conversion\n[INFO] BUILD SUCCESS\n";

        assert_eq!(classify(output), None);
    }

    #[test]
    fn a_failure_the_words_do_not_name_has_no_verdict() {
        let output = "[ERROR] Failed to execute goal: could not resolve dependencies\n";

        assert_eq!(classify(output), None);
    }
}
