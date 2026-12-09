//! Model management: curated catalog (no GPU up to 24 GB cards), local GGUF listing/deletion and Hugging Face
//! search/listing/download.

use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use crate::host::{AppHandle, Emitter, Manager};

use crate::state::AppState;

#[derive(Serialize, Clone)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub repo: &'static str,
    pub file: &'static str,
    /// GiB
    pub size_gb: f32,
    /// mixture of experts: only a few billion parameters work per token, so it stays fast with part of
    /// it (or all of it) in system RAM
    pub moe: bool,
    /// refusals removed (abliterated / fine-tuned): offered, but never the automatic recommendation
    pub uncensored: bool,
    pub tag: &'static str,
    pub desc_en: &'static str,
}

/// Curated models from 4 GB cards (or no GPU at all) up to 24 GB, **best quality first**: the window
/// recommends the first one that runs well on this PC (gui/fit.rs `recommend`).
pub fn catalog() -> Vec<CatalogEntry> {
    vec![
        CatalogEntry {
            id: "qwen4-35b-a3b-unc-q4km",
            name: "Qwen4 35B-A3B Uncensored · Q4_K_M",
            repo: "bartowski/OpenUncensored_Qwen4-35B-A3B-Uncensored-GGUF",
            file: "OpenUncensored_Qwen4-35B-A3B-Uncensored-Q4_K_M.gguf",
            size_gb: 34.75,
            moe: true,
            uncensored: true,
            tag: "Max quality",
            desc_en: "Qwen4 MoE (57B weights, 3B active) with refusals removed. Wants a 24 GB card and 32 GB of RAM; the experts that don't fit live in RAM.",
        },
        CatalogEntry {
            id: "qwen4-35b-a3b-unc-iq4xs",
            name: "Qwen4 35B-A3B Uncensored · IQ4_XS",
            repo: "bartowski/OpenUncensored_Qwen4-35B-A3B-Uncensored-GGUF",
            file: "OpenUncensored_Qwen4-35B-A3B-Uncensored-IQ4_XS.gguf",
            size_gb: 30.01,
            moe: true,
            uncensored: true,
            tag: "24 GB",
            desc_en: "Nearly Q4_K_M quality in less memory: a 24 GB card, or 16 GB plus 32 GB of RAM.",
        },
        CatalogEntry {
            id: "qwen4-35b-a3b-unc-iq3xxs",
            name: "Qwen4 35B-A3B Uncensored · IQ3_XXS",
            repo: "bartowski/OpenUncensored_Qwen4-35B-A3B-Uncensored-GGUF",
            file: "OpenUncensored_Qwen4-35B-A3B-Uncensored-IQ3_XXS.gguf",
            size_gb: 26.0,
            moe: true,
            uncensored: true,
            tag: "16 GB",
            desc_en: "Smaller quant for a 16 GB card with 32 GB of RAM. Still fast thanks to only 3B active parameters.",
        },
        CatalogEntry {
            id: "qwen4-35b-a3b-unc-iq2xs",
            name: "Qwen4 35B-A3B Uncensored · IQ2_XS",
            repo: "bartowski/OpenUncensored_Qwen4-35B-A3B-Uncensored-GGUF",
            file: "OpenUncensored_Qwen4-35B-A3B-Uncensored-IQ2_XS.gguf",
            size_gb: 21.97,
            moe: true,
            uncensored: true,
            tag: "Smallest",
            desc_en: "Smallest usable quant: 12 GB card + 32 GB RAM, or a 24 GB card alone. Noticeably less precise.",
        },
        CatalogEntry {
            id: "qwen38-27b-q4kxl",
            name: "Qwen3.8 27B · Q4_K_XL",
            repo: "unsloth/Qwen3.8-27B-GGUF",
            file: "Qwen3.8-27B-UD-Q4_K_XL.gguf",
            size_gb: 16.35,
            moe: false,
            uncensored: false,
            tag: "Max quality",
            desc_en: "Highest quality. Fits a 20–24 GB card; on 16 GB a few layers spill into system RAM and it gets noticeably slower.",
        },
        CatalogEntry {
            id: "qwen38-27b-iq4xs",
            name: "Qwen3.8 27B · IQ4_XS",
            repo: "unsloth/Qwen3.8-27B-GGUF",
            file: "Qwen3.8-27B-UD-IQ4_XS.gguf",
            size_gb: 13.27,
            moe: false,
            uncensored: false,
            tag: "Best for 16 GB",
            desc_en: "Top quality that fits fully in a 16 GB card. Strong reasoning, coding, multilingual.",
        },
        CatalogEntry {
            id: "qwen38-27b-q3kxl",
            name: "Qwen3.8 27B · Q3_K_XL",
            repo: "unsloth/Qwen3.8-27B-GGUF",
            file: "Qwen3.8-27B-UD-Q3_K_XL.gguf",
            size_gb: 12.24,
            moe: false,
            uncensored: false,
            tag: "Long context",
            desc_en: "Slightly smaller quant – leaves more VRAM for a longer context window.",
        },
        CatalogEntry {
            id: "qwen36-35b-a3b-q4km",
            name: "Qwen3.6 35B-A3B MoE · Q4_K_M",
            repo: "unsloth/Qwen3.6-35B-A3B-GGUF",
            file: "Qwen3.6-35B-A3B-UD-Q4_K_M.gguf",
            size_gb: 20.61,
            moe: true,
            uncensored: false,
            tag: "Fast + RAM offload",
            desc_en: "Better MoE quant; some experts live in system RAM (auto-fitted). Still fast.",
        },
        CatalogEntry {
            id: "qwen36-35b-a3b-iq3s",
            name: "Qwen3.6 35B-A3B MoE · IQ3_S",
            repo: "unsloth/Qwen3.6-35B-A3B-GGUF",
            file: "Qwen3.6-35B-A3B-UD-IQ3_S.gguf",
            size_gb: 12.74,
            moe: true,
            uncensored: false,
            tag: "Fastest",
            desc_en: "Mixture-of-experts with only 3B active parameters – very fast on a GPU, and still usable on a CPU with 32 GB of RAM.",
        },
        CatalogEntry {
            id: "gemma4-12b-q5kxl",
            name: "Gemma 4 12B · Q5_K_XL",
            repo: "unsloth/gemma-4-12b-it-GGUF",
            file: "gemma-4-12b-it-UD-Q5_K_XL.gguf",
            size_gb: 8.01,
            moe: false,
            uncensored: false,
            tag: "Best for 16 GB Mac",
            desc_en: "Google's Gemma 4 12B, near full quality. Fits a 16 GB Mac (or a 10–12 GB card) entirely on the GPU with room for context.",
        },
        CatalogEntry {
            id: "qwen35-9b-q8",
            name: "Qwen3.5 9B · Q8_0",
            repo: "unsloth/Qwen3.5-9B-GGUF",
            file: "Qwen3.5-9B-Q8_0.gguf",
            size_gb: 8.88,
            moe: false,
            uncensored: false,
            tag: "Best for 10–12 GB",
            desc_en: "Near-lossless 9B. Fits a 10–12 GB card with room for a long context.",
        },
        CatalogEntry {
            id: "lfm25-24b-a2b-iq3xxs",
            name: "LFM2.5 24B-A2B MoE · IQ3_XXS",
            repo: "unsloth/LFM2.5-24B-A2B-GGUF",
            file: "LFM2.5-24B-A2B-UD-IQ3_XXS.gguf",
            size_gb: 8.34,
            moe: true,
            uncensored: false,
            tag: "Fast on a 16 GB Mac",
            desc_en: "Liquid AI's mixture-of-experts with only 2B active parameters: very quick replies, fits a 16 GB Mac or a 10–12 GB card.",
        },
        CatalogEntry {
            id: "gemma4-12b-q4kxl",
            name: "Gemma 4 12B · Q4_K_XL",
            repo: "unsloth/gemma-4-12b-it-GGUF",
            file: "gemma-4-12b-it-UD-Q4_K_XL.gguf",
            size_gb: 6.86,
            moe: false,
            uncensored: false,
            tag: "16 GB Mac + other apps",
            desc_en: "Smaller Gemma 4 12B: leaves memory free on a 16 GB Mac for the browser and other apps. Fits a 10 GB card.",
        },
        CatalogEntry {
            id: "gemma4-12b-unc-q4km",
            name: "Gemma 4 12B Uncensored · Q4_K_M",
            repo: "HauhauCS/Gemma4-12B-QAT-Uncensored-HauhauCS-Balanced",
            file: "Gemma4-12B-QAT-Uncensored-HauhauCS-Balanced-Q4_K_M.gguf",
            size_gb: 6.87,
            moe: false,
            uncensored: true,
            tag: "16 GB Mac",
            desc_en: "Gemma 4 12B with refusals removed (HauhauCS, from the QAT weights). Fits a 16 GB Mac or a 10 GB card.",
        },
        CatalogEntry {
            id: "qwen35-9b-abl-q6k",
            name: "Qwen3.5 9B Abliterated · Q6_K",
            repo: "mradermacher/Huihui-Qwen3.5-9B-abliterated-GGUF",
            file: "Huihui-Qwen3.5-9B-abliterated.Q6_K.gguf",
            size_gb: 6.85,
            moe: false,
            uncensored: true,
            tag: "16 GB Mac",
            desc_en: "Qwen3.5 9B with refusals removed (huihui-ai). Near-lossless quant that fits a 16 GB Mac or a 10 GB card.",
        },
        CatalogEntry {
            id: "qwen35-9b-q4km",
            name: "Qwen3.5 9B · Q4_K_M",
            repo: "unsloth/Qwen3.5-9B-GGUF",
            file: "Qwen3.5-9B-Q4_K_M.gguf",
            size_gb: 5.29,
            moe: false,
            uncensored: false,
            tag: "Best for 8 GB",
            desc_en: "Small and snappy. Fits an 8 GB card, huge context window, leaves room for games/other apps.",
        },
        CatalogEntry {
            id: "qwen35-4b-q4km",
            name: "Qwen3.5 4B · Q4_K_M",
            repo: "unsloth/Qwen3.5-4B-GGUF",
            file: "Qwen3.5-4B-Q4_K_M.gguf",
            size_gb: 2.55,
            moe: false,
            uncensored: false,
            tag: "Laptop / no GPU",
            desc_en: "Runs on a 4–6 GB card or on the processor alone at a usable speed. Good for everyday questions.",
        },
        CatalogEntry {
            id: "qwen35-2b-q4km",
            name: "Qwen3.5 2B · Q4_K_M",
            repo: "unsloth/Qwen3.5-2B-GGUF",
            file: "Qwen3.5-2B-Q4_K_M.gguf",
            size_gb: 1.19,
            moe: false,
            uncensored: false,
            tag: "Tiny",
            desc_en: "For older PCs (a 2–4 GB card or about 6 GB of RAM). Fast anywhere, but noticeably less capable.",
        },
    ]
}

#[derive(Serialize)]
pub struct LocalModel {
    pub file: String,
    pub size: u64,
    pub modified: i64,
    pub active: bool,
    /// its vision projector is installed: it can read images
    pub vision: bool,
    /// the Hugging Face repo it came from is known, so a projector can be looked for
    pub repo: Option<String>,
}

/// GGUF files in the models folder (projectors/imatrix files and the embedding subfolder excluded).
pub fn local_models(state: &AppState) -> Vec<LocalModel> {
    let active = state.info.read().model.clone();
    let sources = sources(state);
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&state.paths.models) {
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if !p.is_file() || !lower.ends_with(".gguf") || lower.starts_with("mmproj") || lower.ends_with(PROJECTOR_SUFFIX) || lower.contains("imatrix") {
                continue;
            }
            let md = e.metadata().ok();
            v.push(LocalModel {
                active: active.as_deref() == Some(name.as_str()),
                size: md.as_ref().map(|m| m.len()).unwrap_or(0),
                modified: md
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0),
                vision: projector_path(state, &name).exists(),
                repo: model_repo(&sources, &name),
                file: name,
            });
        }
    }
    v.sort_by_key(|m| std::cmp::Reverse(m.modified));
    v
}

fn safe_file_name(file: &str) -> Result<String> {
    let name = std::path::Path::new(file)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("bad file name"))?;
    if !name.to_lowercase().ends_with(".gguf") {
        return Err(anyhow!("only .gguf files are supported"));
    }
    Ok(name.to_string())
}

pub async fn delete_model(app: &AppHandle, file: &str) -> Result<()> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let name = safe_file_name(file)?;
    if state.info.read().model.as_deref() == Some(name.as_str()) {
        crate::server::stop_llm(app).await;
    }
    let p = state.paths.models.join(&name);
    tokio::fs::remove_file(&p).await?;
    let _ = tokio::fs::remove_file(projector_path(&state, &name)).await;
    let cleared = {
        let mut s = state.settings.write();
        let hit = s.last_model.as_deref() == Some(name.as_str());
        if hit {
            s.last_model = None;
        }
        hit
    };
    if cleared {
        state.save_settings();
    }
    Ok(())
}

/// Download `repo/path` (a .gguf inside a Hugging Face repo) into the models folder.
pub async fn download_model(app: &AppHandle, repo: &str, path: &str) -> Result<String> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let name = safe_file_name(path)?;
    let mut parts = repo.split('/');
    let valid = |s: Option<&str>| s.is_some_and(|s| !s.is_empty() && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    if !(valid(parts.next()) && valid(parts.next()) && parts.next().is_none()) {
        return Err(anyhow!("`{repo}` is not a Hugging Face repository (owner/name)"));
    }
    let id = format!("model:{name}");
    let cancel = Arc::new(AtomicBool::new(false));
    {
        // two downloads of the same file would write into the same .part
        let mut d = state.downloads.lock();
        if d.contains_key(&id) {
            return Err(anyhow!("{name} is already downloading"));
        }
        d.insert(id.clone(), cancel.clone());
    }
    let url = format!(
        "https://huggingface.co/{repo}/resolve/main/{}?download=true",
        path.split('/').map(|s| urlencoding::encode(s).into_owned()).collect::<Vec<_>>().join("/")
    );
    let dest = state.paths.models.join(&name);
    let sha = hf_sha256(&state.http, repo, path).await;
    if sha.is_none() {
        state.log(format!("[models] no SHA-256 from Hugging Face for {repo}/{path}: the download is not checked"));
    }
    let r = crate::download::download(app, &id, &name, &url, &dest, sha.as_deref(), cancel).await;
    state.downloads.lock().remove(&id);
    if r.is_ok() {
        remember_source(&state, &name, repo);
    }
    if let Err(e) = &r {
        let _ = app.emit("download-progress", json!({"id": id, "label": name, "error": e.to_string()}));
    }
    r.map(|_| name)
}

/// A model's vision projector is stored next to it as `<model stem>.mmproj.gguf` (left out of the model list).
const PROJECTOR_SUFFIX: &str = ".mmproj.gguf";

pub fn projector_path(state: &AppState, model_file: &str) -> std::path::PathBuf {
    let stem = model_file.strip_suffix(".gguf").unwrap_or(model_file);
    state.paths.models.join(format!("{stem}{PROJECTOR_SUFFIX}"))
}

/// models/sources.json: which Hugging Face repo each downloaded model came from.
fn sources(state: &AppState) -> Value {
    std::fs::read_to_string(state.paths.models.join("sources.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}))
}

fn remember_source(state: &AppState, file: &str, repo: &str) {
    let mut s = sources(state);
    s[file] = json!(repo);
    let _ = std::fs::write(state.paths.models.join("sources.json"), s.to_string());
}

/// The repo of a local model: remembered at download, or the catalog's for a catalog file.
fn model_repo(sources: &Value, file: &str) -> Option<String> {
    sources[file].as_str().map(String::from).or_else(|| catalog().into_iter().find(|c| c.file == file).map(|c| c.repo.to_string()))
}

/// The projector file to take from a repo's file list: F16 first (what llama.cpp suggests), then BF16,
/// F32, anything else. None when the repo has none (a text-only model).
pub fn pick_projector(paths: &[&str]) -> Option<String> {
    let mm: Vec<&&str> = paths.iter().filter(|p| p.rsplit('/').next().is_some_and(|n| n.to_lowercase().starts_with("mmproj") && n.ends_with(".gguf"))).collect();
    ["f16", "bf16", "f32", ""]
        .iter()
        // ("-f16.gguf", not "f16.gguf": BF16 ends in f16 too)
        .find_map(|q| mm.iter().find(|p| q.is_empty() || p.to_lowercase().ends_with(&format!("-{q}.gguf"))))
        .map(|p| p.to_string())
}

/// Downloads the vision projector for an installed model (from the repo it came from), so it can read
/// images from the next load on. Returns the projector's file name.
pub async fn add_vision(app: &AppHandle, model_file: &str) -> Result<String> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let name = safe_file_name(model_file)?;
    let repo = model_repo(&sources(&state), &name).ok_or_else(|| anyhow!("Lumen doesn't know which Hugging Face repository {name} came from"))?;
    let tree: Value = state
        .http
        .get(format!("https://huggingface.co/api/models/{repo}/tree/main"))
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let paths: Vec<&str> = tree.as_array().into_iter().flatten().filter_map(|f| f["path"].as_str()).collect();
    let path = pick_projector(&paths).ok_or_else(|| anyhow!("{repo} has no vision projector (mmproj): this model reads text only"))?;
    let dest = projector_path(&state, &name);
    let label = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let id = format!("vision:{name}");
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut d = state.downloads.lock();
        if d.contains_key(&id) {
            return Err(anyhow!("already downloading"));
        }
        d.insert(id.clone(), cancel.clone());
    }
    let url = format!("https://huggingface.co/{repo}/resolve/main/{}?download=true", urlencoding::encode(&path));
    let sha = lfs_sha256(&tree, &path);
    let r = crate::download::download(app, &id, &label, &url, &dest, sha.as_deref(), cancel).await;
    state.downloads.lock().remove(&id);
    if let Err(e) = &r {
        let _ = app.emit("download-progress", json!({"id": id, "label": label, "error": e.to_string()}));
    }
    r.map(|_| label)
}

/// The SHA-256 Hugging Face publishes for a file stored with Git LFS (every GGUF is): from the repo tree
/// of the file's folder. None when the lookup fails (the download then goes unchecked, as before).
pub async fn hf_sha256(http: &reqwest::Client, repo: &str, path: &str) -> Option<String> {
    let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let enc = |s: &str| s.split('/').filter(|p| !p.is_empty()).map(|p| urlencoding::encode(p).into_owned()).collect::<Vec<_>>().join("/");
    let url = if dir.is_empty() {
        format!("https://huggingface.co/api/models/{repo}/tree/main")
    } else {
        format!("https://huggingface.co/api/models/{repo}/tree/main/{}", enc(dir))
    };
    let tree: Value = http.get(url).timeout(std::time::Duration::from_secs(30)).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
    lfs_sha256(&tree, path)
}

fn lfs_sha256(tree: &Value, path: &str) -> Option<String> {
    let entry = tree.as_array()?.iter().find(|f| f["path"].as_str() == Some(path))?;
    crate::download::parse_sha256(entry["lfs"]["oid"].as_str()?)
}

pub fn cancel_download(state: &AppState, id: &str) {
    if let Some(c) = state.downloads.lock().get(id) {
        c.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Accepts "owner/repo" or any huggingface.co URL and lists the GGUF files in it.
pub async fn list_repo(state: &AppState, input: &str) -> Result<Value> {
    let s = input.trim().trim_end_matches('/');
    let s = s
        .strip_prefix("https://huggingface.co/")
        .or_else(|| s.strip_prefix("http://huggingface.co/"))
        .or_else(|| s.strip_prefix("huggingface.co/"))
        .unwrap_or(s);
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() < 2 {
        return Err(anyhow!("use the form owner/repo"));
    }
    let repo = format!("{}/{}", parts[0], parts[1]);
    let tree: Value = state
        .http
        .get(format!("https://huggingface.co/api/models/{repo}/tree/main?recursive=true"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let files: Vec<Value> = tree
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| {
            let p = f["path"].as_str().unwrap_or("").to_lowercase();
            p.ends_with(".gguf") && !p.contains("mmproj") && !p.contains("imatrix") && !p.contains("-of-0")
        })
        .map(|f| json!({"path": f["path"], "size": f["size"]}))
        .collect();
    Ok(json!({ "repo": repo, "files": files }))
}

/// Search Hugging Face for GGUF repos.
pub async fn search_hf(state: &AppState, query: &str) -> Result<Value> {
    let url = format!(
        "https://huggingface.co/api/models?search={}&filter=gguf&sort=downloads&limit=20",
        urlencoding::encode(query)
    );
    let v: Value = state.http.get(url).send().await?.error_for_status()?.json().await?;
    let out: Vec<Value> = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| json!({"id": m["id"], "downloads": m["downloads"], "likes": m["likes"]}))
        .collect();
    Ok(json!(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shape of Hugging Face's tree API: the LFS oid is the file's SHA-256.
    #[test]
    fn lfs_hash_comes_from_the_repo_tree() {
        let oid = "ab".repeat(32);
        let tree = json!([
            {"type": "file", "path": "README.md", "size": 10},
            {"type": "file", "path": "Q4/model-Q4.gguf", "size": 5, "lfs": {"oid": oid, "size": 5}}
        ]);
        assert_eq!(lfs_sha256(&tree, "Q4/model-Q4.gguf"), Some(oid));
        assert_eq!(lfs_sha256(&tree, "README.md"), None);
        assert_eq!(lfs_sha256(&tree, "missing.gguf"), None);
    }

    /// The projector of a repo (real unsloth file names): F16 preferred, none for a text-only repo.
    #[test]
    fn picks_the_vision_projector() {
        assert_eq!(pick_projector(&["Qwen3.5-4B-Q4_K_M.gguf", "mmproj-BF16.gguf", "mmproj-F16.gguf", "mmproj-F32.gguf"]).as_deref(), Some("mmproj-F16.gguf"));
        assert_eq!(pick_projector(&["a.gguf", "mmproj-BF16.gguf"]).as_deref(), Some("mmproj-BF16.gguf"));
        assert_eq!(pick_projector(&["a.gguf", "README.md"]), None);
        // the catalog is ordered best quality first and every entry is a real file name
        let c = catalog();
        assert!(c.windows(2).all(|w| w[0].id != w[1].id));
        assert!(c.iter().all(|e| e.file.ends_with(".gguf") && e.size_gb > 0.5));
    }
}