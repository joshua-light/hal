use std::fmt;
use std::str::FromStr;

use super::{titled, LinkError};

/// `<prefix>: <title>` for a session about a pull request, falling back to
/// `<prefix>: <repo>#<n>` when the link carried no usable title.
pub(super) fn pull_request_titled(
    prefix: &str,
    pr: &PullRequestUrl,
    title: Option<&str>,
) -> String {
    let subject = title
        .filter(|t| !t.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match pr.number() {
            Some(n) => format!("{}#{}", pr.repo(), n),
            None => pr.repo().to_string(),
        });
    titled(prefix, &subject)
}

/// A pull request's web URL, repository slug and PR number. Bitbucket URLs
/// also name the project that owns the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestUrl {
    url: String,
    host: String,
    bitbucket_project: Option<String>,
    repo: String,
    number: Option<u64>,
}

impl PullRequestUrl {
    pub fn as_str(&self) -> &str {
        &self.url
    }

    /// The repository slug named in the URL path.
    pub fn repo(&self) -> &str {
        &self.repo
    }

    pub(crate) fn bitbucket_project(&self) -> Option<&str> {
        self.bitbucket_project.as_deref()
    }

    pub(crate) fn matches_bitbucket_origin(&self, origin: &str) -> bool {
        let Some(project) = self.bitbucket_project() else {
            return false;
        };
        let Some((scheme, location)) = origin.split_once("://") else {
            return false;
        };
        let Some((authority, path)) = location.split_once('/') else {
            return false;
        };
        let path = match scheme {
            "ssh" => Some(path),
            "https" | "http" => path.strip_prefix("scm/"),
            _ => None,
        };
        let Some((origin_project, origin_repo)) = path.and_then(|p| p.split_once('/')) else {
            return false;
        };
        let origin_repo = origin_repo.strip_suffix(".git").unwrap_or(origin_repo);
        host(authority).eq_ignore_ascii_case(&self.host)
            && origin_project.eq_ignore_ascii_case(project)
            && origin_repo.eq_ignore_ascii_case(&self.repo)
    }

    /// The pull request number, when the path has one.
    pub fn number(&self) -> Option<u64> {
        self.number
    }
}

impl fmt::Display for PullRequestUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.url)
    }
}

fn host(authority: &str) -> &str {
    let host_and_port = authority.rsplit('@').next().unwrap_or(authority);
    host_and_port
        .rsplit_once(':')
        .filter(|(_, port)| port.parse::<u16>().is_ok())
        .map_or(host_and_port, |(host, _)| host)
}

impl FromStr for PullRequestUrl {
    type Err = LinkError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || LinkError::BadPullRequest(s.to_string());
        let after_scheme = s
            .strip_prefix("https://")
            .or_else(|| s.strip_prefix("http://"))
            .ok_or_else(bad)?;
        let (authority, path) = after_scheme.split_once('/').ok_or_else(bad)?;
        let path = path.split(['?', '#']).next().unwrap_or("");
        let segments: Vec<&str> = path.split('/').filter(|seg| !seg.is_empty()).collect();

        let after = |marker: &str| {
            segments
                .iter()
                .position(|seg| *seg == marker)
                .and_then(|i| segments.get(i + 1))
        };
        let before = |marker: &str| {
            segments
                .iter()
                .position(|seg| *seg == marker)
                .filter(|i| *i >= 2)
                .map(|i| &segments[i - 1])
        };
        let bitbucket = segments.windows(4).find_map(|s| match s {
            ["projects", project, "repos", repo] => Some((*project, *repo)),
            _ => None,
        });
        let (bitbucket_project, repo) = match bitbucket {
            Some((project, repo)) => (Some(project.to_string()), repo),
            None => (None, *before("pull").ok_or_else(bad)?),
        };
        let number = after("pull-requests")
            .or_else(|| after("pull"))
            .and_then(|n| n.parse().ok());

        Ok(PullRequestUrl {
            url: s.to_string(),
            host: host(authority).to_string(),
            bitbucket_project,
            repo: repo.to_string(),
            number,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::tests::PR;

    #[test]
    fn pull_request_url_names_its_repo() {
        let bb: PullRequestUrl = format!("{}/overview?commentId=1", PR).parse().unwrap();
        assert_eq!(bb.repo(), "sample-project");
        assert_eq!(bb.bitbucket_project(), Some("APP"));
        assert_eq!(bb.number(), Some(11280));
        let gh: PullRequestUrl = "https://github.com/octo/hal/pull/7/files".parse().unwrap();
        assert_eq!(gh.repo(), "hal");
        assert_eq!(gh.bitbucket_project(), None);
        assert_eq!(gh.number(), Some(7));
        let unnumbered: PullRequestUrl =
            "https://bitbucket.example.com/projects/X/repos/thing/pull-requests/"
                .parse()
                .unwrap();
        assert_eq!(unnumbered.number(), None);
        assert!(matches!(
            "https://example.com/nothing/here".parse::<PullRequestUrl>(),
            Err(LinkError::BadPullRequest(_))
        ));
        assert!(matches!(
            "ftp://example.com/repos/x/pull-requests/1".parse::<PullRequestUrl>(),
            Err(LinkError::BadPullRequest(_))
        ));
    }

    #[test]
    fn a_bitbucket_origin_matches_the_host_project_and_repo() {
        let pr: PullRequestUrl = PR.parse().unwrap();
        assert!(
            pr.matches_bitbucket_origin("https://BITBUCKET.example.com/scm/app/Sample-Project.git")
        );
        assert!(pr.matches_bitbucket_origin(
            "ssh://git@bitbucket.example.com:7999/app/Sample-Project.git"
        ));
        assert!(
            !pr.matches_bitbucket_origin("https://other.example.com/scm/app/sample-project.git")
        );
        assert!(!pr.matches_bitbucket_origin(
            "https://bitbucket.example.com/scm/other/sample-project.git"
        ));
        assert!(!pr
            .matches_bitbucket_origin("ssh://git@bitbucket.example.com:7999/app/another-repo.git"));
        assert!(!pr.matches_bitbucket_origin(
            "https://bitbucket.example.com/other/app/sample-project.git"
        ));
    }
}
