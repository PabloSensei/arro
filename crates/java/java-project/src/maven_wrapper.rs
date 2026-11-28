//! The Maven Wrapper of a new project, as the official wrapper 3.3.4 writes it in the
//! `only-script` mode: two scripts and the properties file, and no jar. The first run of
//! `mvnw` downloads Maven from Maven Central itself, so a machine without Maven needs
//! nothing installed and nothing downloaded before the project builds.
//!
//! The scripts are copied unchanged from Apache Maven Wrapper 3.3.4
//! (https://github.com/apache/maven-wrapper, tag `maven-wrapper-3.3.4`), Apache-2.0;
//! their license header stays at the top of each file.

use std::path::Path;

/// The version of the wrapper whose scripts are here.
pub(crate) const WRAPPER_VERSION: &str = "3.3.4";
/// The release the wrapper names when the IDE has downloaded no copy of Maven yet: the
/// newest stable release of Maven Central when this code was written, which is what the
/// Download Maven button resolved then.
pub(crate) const PINNED_MAVEN: &str = "3.10.0";

const MVNW: &str = include_str!("../assets/maven-wrapper/mvnw");
const MVNW_CMD: &str = include_str!("../assets/maven-wrapper/mvnw.cmd");

/// The files of the wrapper of `version`, as paths inside the project and their text. A
/// command script keeps the CRLF line ends of a batch file; the shell script keeps LF.
pub fn files(version: &str) -> Vec<(String, String)> {
    vec![
        ("mvnw".to_owned(), unix_lines(MVNW)),
        ("mvnw.cmd".to_owned(), windows_lines(MVNW_CMD)),
        (
            ".mvn/wrapper/maven-wrapper.properties".to_owned(),
            properties(version),
        ),
    ]
}

/// The version the wrapper of a new project names: the newest copy the IDE downloaded
/// with the Download Maven button, else the pinned release. No request is made: a
/// project is written whether the machine is online or not.
pub fn distribution_version(data_dir: &Path) -> String {
    crate::maven::bundled_home(data_dir)
        .and_then(|home| {
            home.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| PINNED_MAVEN.to_owned())
}

/// The properties file of the wrapper. The address is https and names Maven Central
/// itself: the wrapper downloads the distribution from the official repository.
fn properties(version: &str) -> String {
    format!(
        "wrapperVersion={WRAPPER_VERSION}\n\
         distributionType=only-script\n\
         distributionUrl=https://repo.maven.apache.org/maven2/org/apache/maven/apache-maven/\
         {version}/apache-maven-{version}-bin.zip\n"
    )
}

/// The text with LF line ends only.
fn unix_lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// The text with CRLF line ends, as a batch file of Windows has.
fn windows_lines(text: &str) -> String {
    unix_lines(text).replace('\n', "\r\n")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{PINNED_MAVEN, WRAPPER_VERSION, distribution_version, files};

    fn file<'a>(files: &'a [(String, String)], name: &str) -> &'a str {
        files
            .iter()
            .find(|(path, _)| path == name)
            .map(|(_, text)| text.as_str())
            .unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn the_wrapper_has_two_scripts_and_the_properties_of_the_only_script_mode() {
        let written = files(PINNED_MAVEN);

        assert!(file(&written, "mvnw").starts_with("#!/bin/sh\n"));
        assert!(
            file(&written, "mvnw").contains("Apache License"),
            "the license header of the official script stays"
        );
        let command = file(&written, "mvnw.cmd");
        assert!(command.starts_with("<# : batch portion\r\n"), "{command}");
        assert!(
            !command.split("\r\n").any(|line| line.contains('\n')),
            "a batch file keeps CRLF line ends"
        );
        assert!(command.contains("Apache License"));

        let properties = file(&written, ".mvn/wrapper/maven-wrapper.properties");
        assert_eq!(
            properties,
            "wrapperVersion=3.3.4\n\
             distributionType=only-script\n\
             distributionUrl=https://repo.maven.apache.org/maven2/org/apache/maven/apache-maven/\
             3.10.0/apache-maven-3.10.0-bin.zip\n"
        );
        assert_eq!(WRAPPER_VERSION, "3.3.4");
        assert!(
            !written.iter().any(|(path, _)| path.ends_with(".jar")),
            "the only-script wrapper writes no jar"
        );
    }

    #[test]
    fn a_downloaded_maven_names_its_version_and_a_machine_without_one_gets_the_pinned_release() {
        let data = test_support::TempDir::new("maven-wrapper-version");
        assert_eq!(distribution_version(data.path()), PINNED_MAVEN);

        let home = data.path().join("tools/maven/3.9.16/bin");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("mvn.cmd"), "").unwrap();
        fs::write(home.join("mvn"), "").unwrap();

        assert_eq!(distribution_version(data.path()), "3.9.16");
        let properties = file(
            &files(&distribution_version(data.path())),
            ".mvn/wrapper/maven-wrapper.properties",
        )
        .to_owned();
        assert!(
            properties.contains("apache-maven-3.9.16-bin.zip"),
            "{properties}"
        );
    }
}
