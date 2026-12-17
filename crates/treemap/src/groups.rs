/// File-type colour groups. The numbers are what the drawing code indexes its
/// palette with, so they must not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Group {
    Other = 0,
    Video = 1,
    Audio = 2,
    Images = 3,
    Archives = 4,
    DiskImages = 5,
    /// Programs, libraries, drivers and build output.
    Programs = 6,
    Code = 7,
    Documents = 8,
    TextData = 9,
    GameAssets = 10,
    /// Windows' own space: page file, hibernation file.
    System = 11,
    /// `<Unknown>` space; never returned by [`group_of`].
    Unknown = 12,
}

impl Group {
    pub const ALL: [Group; 13] = [
        Group::Other,
        Group::Video,
        Group::Audio,
        Group::Images,
        Group::Archives,
        Group::DiskImages,
        Group::Programs,
        Group::Code,
        Group::Documents,
        Group::TextData,
        Group::GameAssets,
        Group::System,
        Group::Unknown,
    ];
}

const TABLE: &[(Group, &[&str])] = &[
    (
        Group::Video,
        &[
            "mp4", "mkv", "avi", "mov", "wmv", "webm", "flv", "m4v", "mpg", "mpeg", "m2ts", "mts",
            "vob", "3gp",
        ],
    ),
    (
        Group::Audio,
        &[
            "mp3", "wav", "flac", "aac", "ogg", "opus", "m4a", "wma", "aiff", "aif", "mid", "midi",
            "wem",
        ],
    ),
    (
        Group::Images,
        &[
            "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "heif", "avif",
            "raw", "cr2", "cr3", "nef", "arw", "dng", "psd", "svg", "ico", "tga", "dds", "exr",
            "hdr",
        ],
    ),
    (
        Group::Archives,
        &[
            "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "lz4", "lzma", "cab",
            "nupkg", "crate", "whl", "jar",
        ],
    ),
    (
        Group::DiskImages,
        &[
            "iso", "img", "vhd", "vhdx", "vmdk", "vdi", "qcow2", "wim", "esd", "dmg", "avhdx",
        ],
    ),
    (
        Group::Programs,
        &[
            "exe", "dll", "sys", "msi", "msix", "appx", "msp", "so", "dylib", "ocx", "node", "pyd",
            "pdb", "lib", "a", "o", "obj", "pch", "ilk", "rlib", "rmeta", "wasm", "class", "apk",
        ],
    ),
    (
        Group::Code,
        &[
            "rs", "c", "h", "cc", "cpp", "hpp", "cs", "java", "kt", "go", "py", "rb", "php",
            "swift", "js", "mjs", "cjs", "jsx", "ts", "tsx", "vue", "svelte", "html", "htm", "css",
            "scss", "sass", "less", "lua", "sh", "ps1", "bat", "cmd", "sql", "dart", "gd",
            "shader", "hlsl", "glsl", "ipynb",
        ],
    ),
    (
        Group::Documents,
        &[
            "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "epub",
            "pages", "key",
        ],
    ),
    (
        Group::TextData,
        &[
            "txt", "md", "json", "jsonl", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf",
            "csv", "tsv", "log", "db", "sqlite", "sqlite3", "lock", "map", "parquet", "npy",
        ],
    ),
    (
        Group::GameAssets,
        &[
            "pak", "bdt", "bhd", "starpak", "rpack", "toc", "cas", "xpak", "uasset", "uexp",
            "ubulk", "umap", "utoc", "ucas", "bundle", "assets", "ress", "resource", "unity3d",
            "vpk", "bsa", "ba2", "forge", "pck", "wad", "bnk", "rpf", "big", "arc", "cpk",
        ],
    ),
];

/// Windows' own files, by exact name.
const SYSTEM_NAMES: &[&str] = &["pagefile.sys", "hiberfil.sys", "swapfile.sys"];

/// The colour group of a file, from its name.
pub fn group_of(name: &str) -> Group {
    if SYSTEM_NAMES.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        return Group::System;
    }
    let Some(ext) = ext_of(name) else {
        return Group::Other;
    };
    TABLE
        .iter()
        .find(|(_, exts)| exts.iter().any(|e| e.eq_ignore_ascii_case(ext)))
        .map_or(Group::Other, |&(g, _)| g)
}

/// The file's extension, as written, when it has a usable one: names starting with a
/// dot, without a dot, or with an extension over 8 characters have none.
pub fn ext_of(name: &str) -> Option<&str> {
    let ext = match name.rfind('.') {
        Some(0) | None => return None,
        Some(i) => &name[i + 1..],
    };
    (!ext.is_empty() && ext.len() <= 8).then_some(ext)
}
