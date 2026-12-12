//! GitHub page URLs that mean "download this source tree as a ZIP".
use percent_encoding::percent_decode_str;
use reqwest::Url;

/// Top-level paths that are GitHub pages, not accounts.
const RESERVED: &[&str] = &[
    "about",
    "account",
    "apps",
    "articles",
    "blog",
    "business",
    "codespaces",
    "collections",
    "contact",
    "customer-stories",
    "dashboard",
    "developer",
    "discussions",
    "enterprise",
    "events",
    "explore",
    "features",
    "gist",
    "git-guides",
    "github-copilot",
    "issues",
    "join",
    "login",
    "logout",
    "marketplace",
    "mobile",
    "new",
    "notifications",
    "organizations",
    "orgs",
    "partners",
    "password_reset",
    "pricing",
    "pulls",
    "readme",
    "resources",
    "search",
    "security",
    "sessions",
    "settings",
    "signup",
    "site",
    "sponsors",
    "stars",
    "team",
    "topics",
    "trending",
    "users",
    "watching",
    "login-redirect",
];

const MAX_REF_PARTS: usize = 32;

/// Which ref namespace a `refs/...` page link named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Namespace {
    Heads,
    Tags,
}

impl Namespace {
    pub(super) fn prefix(self) -> &'static str {
        match self {
            Self::Heads => "refs/heads/",
            Self::Tags => "refs/tags/",
        }
    }
}

/// What the pasted page names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Spec {
    /// The repository page: the default branch.
    Default,
    /// `/releases/tag/TAG`: the whole remainder is the tag name.
    Tag(String),
    /// `/tree/REF[/PATH]`: slash-separated parts that may be a ref followed by a path.
    Tree(Option<Namespace>, Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Source {
    pub owner: String,
    pub repo: String,
    pub spec: Spec,
}

/// The source behind a `https://github.com/OWNER/REPO[...]` page URL, else `None`.
pub(super) fn parse(url: &Url) -> Option<Source> {
    if url.scheme() != "https"
        || !matches!(url.host_str(), Some("github.com" | "www.github.com"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let mut segments: Vec<&str> = url.path_segments()?.collect();
    if segments.last() == Some(&"") {
        segments.pop();
    }
    if segments.iter().any(|s| s.is_empty()) {
        return None;
    }
    let [owner, repo, rest @ ..] = segments.as_slice() else {
        return None;
    };
    let owner = account(owner)?;
    let repo = repository(repo)?;
    let spec = match rest {
        [] => Spec::Default,
        ["tree", parts @ ..] if !parts.is_empty() => tree(parts)?,
        ["releases", "tag", parts @ ..] if !parts.is_empty() => {
            Spec::Tag(ref_name(&decode(parts)?)?)
        }
        _ => return None,
    };
    Some(Source { owner, repo, spec })
}

fn account(name: &str) -> Option<String> {
    let valid = !name.is_empty()
        && name.len() <= 39
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !RESERVED.contains(&name.to_ascii_lowercase().as_str());
    valid.then(|| name.to_string())
}

fn repository(name: &str) -> Option<String> {
    let name = name.strip_suffix(".git").unwrap_or(name);
    let valid = !name.is_empty()
        && name.len() <= 100
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    valid.then(|| name.to_string())
}

fn decode(parts: &[&str]) -> Option<String> {
    let decoded: Vec<String> = parts
        .iter()
        .map(|p| percent_decode_str(p).decode_utf8().map(|c| c.into_owned()))
        .collect::<Result<_, _>>()
        .ok()?;
    Some(decoded.join("/"))
}

/// A name `git check-ref-format` would accept, as one slash-joined string.
fn ref_name(name: &str) -> Option<String> {
    let bad_char = |c: char| {
        c.is_control() || c.is_whitespace() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    };
    let valid = !name.is_empty()
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains(bad_char)
        && name != "@"
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with(".lock")
                && !part.ends_with('.')
        });
    valid.then(|| name.to_string())
}

fn tree(parts: &[&str]) -> Option<Spec> {
    let name = ref_name(&decode(parts)?)?;
    let mut parts: Vec<String> = name.split('/').map(String::from).collect();
    if parts.len() > MAX_REF_PARTS {
        return None;
    }
    let namespace = match (
        parts.first().map(String::as_str),
        parts.get(1).map(String::as_str),
    ) {
        (Some("refs"), Some("heads")) => Some(Namespace::Heads),
        (Some("refs"), Some("tags")) => Some(Namespace::Tags),
        _ => None,
    };
    if namespace.is_some() {
        parts.drain(..2);
        if parts.is_empty() {
            return None;
        }
    }
    Some(Spec::Tree(namespace, parts))
}
