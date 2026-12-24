use crate::model::Kind;

pub fn error(nerd_font: bool) -> &'static str {
    if nerd_font { "\u{f127}" } else { "!" }
}

pub fn entry(name: &str, kind: Kind, expanded: bool, nerd_font: bool) -> &'static str {
    match (kind, nerd_font) {
        (Kind::Symlink, true) => "\u{f481}",
        (Kind::Symlink, false) => "l",
        (Kind::Folder, true) if expanded => "\u{f115}",
        (Kind::Folder, true) => "\u{f114}",
        (Kind::Folder, false) if expanded => "v",
        (Kind::Folder, false) => ">",
        (_, false) => "-",
        (_, true) => file(&name.to_lowercase()),
    }
}

fn file(name: &str) -> &'static str {
    match name {
        ".gitignore" | ".gitmodules" | ".gitattributes" => "\u{e725}",
        "dockerfile" | "docker-compose.yml" | "docker-compose.yaml" => "\u{e7b0}",
        "package.json" | "package-lock.json" | "bun.lockb" | "yarn.lock" | "pnpm-lock.yaml" => {
            "\u{e718}"
        }
        "license" | "license.md" => "\u{f021}9",
        "makefile" => "\u{e779}",
        "tsconfig.json" | "vite.config.ts" => "\u{e628}",
        "cargo.toml" | "cargo.lock" => "\u{e7a8}",
        "go.mod" | "go.sum" => "\u{e626}",
        "flake.nix" | "flake.lock" => "\u{f313}",
        "readme.md" | "readme.txt" => "\u{f48a}",
        ".env" | ".env.local" | ".env.example" => "\u{e615}",
        ".eslintrc.json" | ".prettierrc" => "\u{f0c8}a",
        "webpack.config.js" => "\u{eb29}",
        _ => name
            .rsplit_once('.')
            .and_then(|(_, extension)| by_extension(extension))
            .unwrap_or("\u{f15b}"),
    }
}

fn by_extension(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "ts" | "tsx" => "\u{e628}",
        "js" | "jsx" | "mjs" | "cjs" => "\u{e781}",
        "py" => "\u{e73c}",
        "rs" => "\u{e7a8}",
        "go" => "\u{e626}",
        "c" | "h" => "\u{e61e}",
        "cpp" | "hpp" => "\u{e61d}",
        "java" => "\u{e738}",
        "rb" => "\u{e791}",
        "lua" => "\u{e620}",
        "sh" | "bash" | "zsh" | "fish" => "\u{e795}",
        "html" | "htm" => "\u{e736}",
        "css" | "scss" | "sass" | "less" => "\u{e749}",
        "json" | "yaml" | "yml" | "toml" => "\u{e60b}",
        "xml" => "\u{f05c}0",
        "md" | "mdx" => "\u{f48a}",
        "nix" => "\u{f313}",
        "sql" => "\u{e706}",
        "vim" => "\u{e62b}",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "ico" | "webp" => "\u{f03e}",
        "zip" | "tar" | "gz" | "bz2" | "xz" | "7z" | "rar" => "\u{f410}",
        "lock" => "\u{f023}",
        "pdf" => "\u{f1c1}",
        "txt" | "log" => "\u{f15c}",
        "diff" | "patch" => "\u{f440}",
        _ => return None,
    })
}
