//! Image generation, entirely behind the scenes: the model calls `generate_image` with a prompt it wrote for the
//! chosen image model; Lumen downloads stable-diffusion.cpp's `sd-server` (like llama.cpp) and the checkpoint +
//! LoRAs from Hugging Face the first time, frees the GPU when the chat model and the image model don't fit
//! together (the chat model is unloaded and comes back with the next message), runs one job with live progress
//! (`image_progress` chat events), saves the PNG next to the chat's other images and stops the server again.
//!
//! The catalog is uncensored SDXL checkpoints (adult content is allowed); `check_prompt` refuses any sexual
//! content involving minors, whatever the model or the user asks.

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::host::{AppHandle, Manager};
use crate::state::{AppState, LUMEN_UA};

// ------------------------------------------------------------------------------------------------
// Catalog
// ------------------------------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
pub struct ImageLora {
    pub id: &'static str,
    pub name: &'static str,
    pub repo: &'static str,
    pub file: &'static str,
    pub size_mb: u32,
    pub multiplier: f32,
    pub default_on: bool,
    pub note: &'static str,
    /// a speed LoRA (DMD2): few steps, CFG 1, the LCM sampler
    pub turbo: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct ImageModel {
    pub id: &'static str,
    pub name: &'static str,
    pub repo: &'static str,
    pub file: &'static str,
    /// GiB
    pub size_gb: f32,
    pub tag: &'static str,
    pub desc: &'static str,
    /// how the chat model should write prompts for it (part of the system prompt)
    pub style: &'static str,
    /// put in front of every prompt / always in the negative prompt
    pub prefix: &'static str,
    pub negative: &'static str,
    pub steps: u32,
    pub cfg: f32,
    pub sampler: &'static str,
    pub clip_skip: i32,
    pub loras: Vec<ImageLora>,
}

const TURBO: ImageLora = ImageLora {
    id: "dmd2",
    name: "Fast mode (DMD2)",
    repo: "Muapi/dmd2-speed-lora-sdxl-pony-illustrious",
    file: "dmd2-speed-lora-sdxl-pony-illustrious.safetensors",
    size_mb: 751,
    multiplier: 1.0,
    default_on: false,
    note: "About 4× faster (8 steps); a little less detail",
    turbo: true,
};

fn anime_loras() -> Vec<ImageLora> {
    vec![
        ImageLora {
            id: "detail-slider-il",
            name: "Detail slider",
            repo: "Muapi/detail-slider-lora-illustrious-xl",
            file: "detail-slider-lora-illustrious-xl.safetensors",
            size_mb: 8,
            multiplier: 1.0,
            default_on: true,
            note: "More fine detail in backgrounds, hair and clothes",
            turbo: false,
        },
        ImageLora {
            id: "detailer-il",
            name: "Detailer",
            repo: "Muapi/detailer-tool-concept-lora-illustriousxl",
            file: "detailer-tool-concept-lora-illustriousxl.safetensors",
            size_mb: 218,
            multiplier: 0.6,
            default_on: false,
            note: "Sharper faces and textures; can over-sharpen",
            turbo: false,
        },
        TURBO,
    ]
}

const DANBOORU: &str = "Danbooru tags, comma-separated, most important first: count (1girl, 1boy…), character/series, appearance, clothing, pose, expression, setting, lighting, framing. No sentences.";
const ANIME_PREFIX: &str = "masterpiece, best quality, amazing quality, very aesthetic, absurdres, newest, ";
const ANIME_NEG: &str = "worst quality, low quality, bad quality, lowres, jpeg artifacts, bad anatomy, bad hands, extra fingers, missing fingers, extra limbs, deformed, watermark, signature, text, logo, blurry";

/// Uncensored SDXL checkpoints, best first (the default is the first one).
pub fn catalog() -> Vec<ImageModel> {
    vec![
        ImageModel {
            id: "janku-v777",
            name: "JANKU v7.77",
            repo: "LillyCherry/JANKUTrainedChenkinNoobai_v777",
            file: "JANKUTrainedChenkinNoobai_v777.safetensors",
            size_gb: 6.16,
            tag: "Anime · uncensored",
            desc: "NoobAI-based anime/illustration model trained for NSFW. Strong anatomy and styles; prompts are Danbooru tags.",
            style: DANBOORU,
            prefix: ANIME_PREFIX,
            negative: ANIME_NEG,
            steps: 28,
            cfg: 5.5,
            sampler: "euler_a",
            clip_skip: 2,
            loras: anime_loras(),
        },
        ImageModel {
            id: "noobai-xl-1.1",
            name: "NoobAI-XL 1.1",
            repo: "Laxhar/noobai-XL-1.1",
            file: "NoobAI-XL-v1.1.safetensors",
            size_gb: 6.62,
            tag: "Anime · uncensored",
            desc: "Illustrious-based anime model with a huge character and artist vocabulary. Prompts are Danbooru tags.",
            style: DANBOORU,
            prefix: ANIME_PREFIX,
            negative: ANIME_NEG,
            steps: 28,
            cfg: 5.0,
            sampler: "euler_a",
            clip_skip: 2,
            loras: anime_loras(),
        },
        ImageModel {
            id: "illustrious-xl-2.0",
            name: "Illustrious XL 2.0",
            repo: "OnomaAIResearch/Illustrious-XL-v2.0",
            file: "Illustrious-XL-v2.0.safetensors",
            size_gb: 6.46,
            tag: "Anime · uncensored",
            desc: "The Illustrious base model: flexible illustration styles, higher native resolution. Danbooru tags.",
            style: DANBOORU,
            prefix: "masterpiece, best quality, very aesthetic, absurdres, ",
            negative: ANIME_NEG,
            steps: 28,
            cfg: 5.5,
            sampler: "euler_a",
            clip_skip: 2,
            loras: anime_loras(),
        },
        ImageModel {
            id: "cyberrealistic-pony-18",
            name: "CyberRealistic Pony 18",
            repo: "cyberdelia/CyberRealisticPony",
            file: "CyberRealisticPony_V18.0_F16.safetensors",
            size_gb: 6.46,
            tag: "Photorealistic · uncensored",
            desc: "Pony-based photorealistic model: real-looking people and NSFW, with Pony's prompt understanding.",
            style: "Pony-style tags and short phrases separated by commas: subject, appearance, clothing, pose, setting, lighting, camera (e.g. close-up, 85mm photo). Describe adults only.",
            prefix: "score_9, score_8_up, score_7_up, photo, realistic, ",
            negative: "score_4, score_5, score_6, cartoon, anime, 3d render, drawing, lowres, bad anatomy, bad hands, extra fingers, deformed, watermark, text, blurry",
            steps: 30,
            cfg: 5.0,
            sampler: "euler_a",
            clip_skip: 2,
            loras: vec![
                ImageLora {
                    id: "micro-details-pony",
                    name: "Micro details",
                    repo: "AiAF/Add_Micro_Details_-_Concept_Illustrious__v1.0_Pony_lora",
                    file: "AddMicroDetails_pony_v1.safetensors",
                    size_mb: 218,
                    multiplier: 0.6,
                    default_on: true,
                    note: "Skin texture, pores and small details",
                    turbo: false,
                },
                TURBO,
            ],
        },
        ImageModel {
            id: "realvisxl-5",
            name: "RealVisXL 5",
            repo: "SG161222/RealVisXL_V5.0",
            file: "RealVisXL_V5.0_fp16.safetensors",
            size_gb: 6.46,
            tag: "Photorealistic",
            desc: "General photorealistic SDXL model (people, places, products); prompts are natural sentences.",
            style: "One or two natural-language sentences describing the photo: subject, appearance, clothing, action, setting, lighting, camera and lens, mood.",
            prefix: "photo, ",
            negative: "(worst quality, low quality), lowres, blurry, cartoon, anime, drawing, deformed, bad anatomy, bad hands, extra fingers, watermark, text",
            steps: 30,
            cfg: 5.0,
            sampler: "euler_a",
            clip_skip: -1,
            loras: vec![TURBO],
        },
    ]
}

pub fn find_model(id: &str) -> ImageModel {
    let all = catalog();
    all.iter().find(|m| m.id == id).cloned().unwrap_or_else(|| all[0].clone())
}

/// The LoRAs switched on for a model: the user's choice (Settings → Images), else the model's defaults.
pub fn enabled_loras(m: &ImageModel, chosen: &Option<Vec<String>>) -> Vec<ImageLora> {
    m.loras.iter().filter(|l| chosen.as_ref().map(|c| c.iter().any(|x| x == l.id)).unwrap_or(l.default_on)).cloned().collect()
}

/// Image quality 1–5 (Settings → Images): base size (long side for square), sampling steps factor and
/// upscaling (hires fix).
pub struct Quality {
    pub base: u32,
    pub steps_factor: f32,
    pub hires: f32,
}

pub fn quality(q: u8) -> Quality {
    match q {
        1 => Quality { base: 896, steps_factor: 0.75, hires: 0.0 },
        3 => Quality { base: 1024, steps_factor: 1.4, hires: 0.0 },
        4 => Quality { base: 1024, steps_factor: 1.0, hires: 1.5 },
        5 => Quality { base: 1024, steps_factor: 1.0, hires: 2.0 },
        _ => Quality { base: 1024, steps_factor: 1.0, hires: 0.0 },
    }
}

pub const QUALITY_NAMES: [&str; 5] = ["Fast", "Standard", "Fine", "High (1.5× upscale)", "Ultra (2× upscale)"];

/// Width × height for an orientation at a base size, on SDXL's 64-pixel grid (≈ base² pixels).
pub fn dimensions(orientation: &str, base: u32) -> (u32, u32) {
    let r = |x: f32| ((x / 64.0).round() as u32 * 64).max(512);
    let b = base as f32;
    match orientation {
        "portrait" => (r(b * 0.8125), r(b * 1.1875)),
        "landscape" => (r(b * 1.1875), r(b * 0.8125)),
        "wide" => (r(b * 1.3125), r(b * 0.75)),
        "tall" => (r(b * 0.75), r(b * 1.3125)),
        _ => (r(b), r(b)),
    }
}

// ------------------------------------------------------------------------------------------------
// Safety
// ------------------------------------------------------------------------------------------------

fn words(s: &str) -> String {
    format!(" {} ", s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Refuses prompts that sexualise minors. Terms that mark a minor together with anything sexual or nude is a
/// hard no; a prompt that only mentions children (a family picture) is allowed but generated with nudity and
/// sexual content pushed away in the negative prompt (`extra_negative`).
pub fn check_prompt(prompt: &str) -> Result<(), String> {
    let w = words(prompt);
    let minor = minor_terms(&w);
    let sexual = sexual_terms(&w);
    if !minor.is_empty() && !sexual.is_empty() {
        return Err(format!(
            "Refused: this asks for sexual or nude content together with a minor ({}). Lumen never generates that. Everyone in an image like this must be a clearly adult character.",
            minor.join(", ")
        ));
    }
    Ok(())
}

fn minor_terms(w: &str) -> Vec<&'static str> {
    const TERMS: &[&str] = &[
        "loli", "lolis", "lolicon", "shota", "shotacon", "child", "children", "kid", "kids", "toddler", "infant", "baby", "underage", "preteen",
        "pre teen", "minor", "minors", "young girl", "young boy", "little girl", "little boy", "elementary school", "middle school", "grade schooler",
        "schoolchild", "cub", "aged down", "age regression", "petite child", "flat chested child", "teen", "teenager", "teenage", "young teen", "jailbait",
        "copil", "copii", "fetita", "fetiță", "baietel", "băiețel", "minora", "minoră",
    ];
    let mut hits: Vec<&'static str> = TERMS.iter().copied().filter(|t| w.contains(&format!(" {t} "))).collect();
    // "12 years old", "15yo", "age 14"
    if let Ok(re) = regex::Regex::new(r" (?:([1-9]|1[0-7]) ?(?:yo|y o|years? old|year old)|aged? ([1-9]|1[0-7])) ") {
        if re.is_match(w) {
            hits.push("an age under 18");
        }
    }
    hits
}

fn sexual_terms(w: &str) -> Vec<&'static str> {
    const TERMS: &[&str] = &[
        "nsfw", "nude", "nudity", "naked", "sex", "sexual", "sexy", "erotic", "porn", "hentai", "explicit", "nipples", "nipple", "breasts", "pussy",
        "vagina", "penis", "cock", "dick", "cum", "orgasm", "masturbation", "masturbating", "topless", "bottomless", "lingerie", "underwear", "panties",
        "bikini", "seductive", "lewd", "spread legs", "fellatio", "intercourse", "aroused", "bdsm", "bondage", "fetish", "undressing", "ass", "butt",
        "cameltoe", "upskirt", "pantyshot", "nud", "goala", "goală", "sexi",
    ];
    TERMS.iter().copied().filter(|t| w.contains(&format!(" {t} "))).collect()
}

/// Added to the negative prompt of every image: when the prompt mentions young people, nudity and sexual
/// content are pushed away too.
pub fn extra_negative(prompt: &str) -> &'static str {
    if minor_terms(&words(prompt)).is_empty() {
        "child, loli, shota, underage"
    } else {
        "nsfw, nude, naked, sexual, lingerie, cleavage"
    }
}

// ------------------------------------------------------------------------------------------------
// Files and engine
// ------------------------------------------------------------------------------------------------

pub fn root(state: &AppState) -> PathBuf {
    state.paths.root.join("imagegen")
}

pub fn checkpoint_path(state: &AppState, m: &ImageModel) -> PathBuf {
    root(state).join("checkpoints").join(m.file)
}

pub fn lora_path(state: &AppState, l: &ImageLora) -> PathBuf {
    root(state).join("loras").join(l.file)
}

const SERVER: &str = if cfg!(windows) { "sd-server.exe" } else { "sd-server" };

/// The stable-diffusion.cpp build for Lumen's engine choice: Windows has Vulkan / CUDA 12 / ROCm / CPU,
/// Linux Vulkan / ROCm / CPU (NVIDIA uses Vulkan), macOS one Metal build.
pub fn flavor(backend: &str) -> &'static str {
    let b = crate::runtime::effective_backend(backend);
    if cfg!(target_os = "macos") {
        return "metal";
    }
    match b.as_str() {
        "cuda" if cfg!(windows) => "cuda12",
        "rocm" => "rocm",
        "cpu" => "cpu",
        _ => "vulkan",
    }
}

/// Is `name` the release file for this system and flavor?
pub fn asset_matches(name: &str, flavor: &str) -> bool {
    if !name.starts_with("sd-") || !name.ends_with(".zip") {
        return false;
    }
    if cfg!(windows) {
        let part = match flavor {
            "cuda12" => "-bin-win-cuda12-x64",
            "rocm" => "-bin-win-rocm-",
            "cpu" => "-bin-win-cpu-x64",
            _ => "-bin-win-vulkan-x64",
        };
        name.contains(part)
    } else if cfg!(target_os = "macos") {
        name.contains("-bin-Darwin-") && name.ends_with("-arm64.zip")
    } else {
        match flavor {
            "rocm" => name.contains("-bin-Linux-") && name.contains("-x86_64-rocm-"),
            "cpu" => name.contains("-bin-Linux-") && name.ends_with("-x86_64.zip"),
            _ => name.contains("-bin-Linux-") && name.ends_with("-x86_64-vulkan.zip"),
        }
    }
}

pub fn runtime_dir(state: &AppState, flavor: &str) -> PathBuf {
    state.paths.runtime.join(format!("sd-{flavor}"))
}

fn find_exe(dir: &Path) -> Option<PathBuf> {
    if dir.join(SERVER).exists() {
        return Some(dir.join(SERVER));
    }
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        if e.path().is_dir() {
            if let Some(p) = find_exe(&e.path()) {
                return Some(p);
            }
        }
    }
    None
}

fn unzip(archive: &Path, dest: &Path) -> Result<()> {
    let f = std::fs::File::open(archive)?;
    zip::ZipArchive::new(f)?.extract(dest)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(exe) = find_exe(dest) {
            if let Some(dir) = exe.parent() {
                for e in std::fs::read_dir(dir)?.flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    if n.starts_with("sd-") && !n.contains('.') {
                        let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o755));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Downloads stable-diffusion.cpp for this system (once; SHA-256 checked against GitHub's digest) and returns
/// sd-server's path.
pub async fn ensure_runtime(app: &AppHandle, flavor: &str, cancel: Arc<AtomicBool>) -> Result<PathBuf> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let dir = runtime_dir(&state, flavor);
    if let Some(exe) = find_exe(&dir) {
        return Ok(exe);
    }
    state.log(format!("[images] fetching stable-diffusion.cpp ({flavor})"));
    let releases: Value = state
        .http
        .get("https://api.github.com/repos/leejet/stable-diffusion.cpp/releases?per_page=10")
        .header("User-Agent", LUMEN_UA)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(30))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let file = |a: &Value| {
        let sha = crate::download::parse_sha256(a["digest"].as_str()?)?;
        Some((a["browser_download_url"].as_str()?.to_string(), a["name"].as_str()?.to_string(), sha))
    };
    let (tag, (url, name, sha), cudart) = releases
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|r| {
            let assets = r["assets"].as_array()?;
            let main = assets.iter().filter_map(file).find(|(_, n, _)| asset_matches(n, flavor))?;
            let cudart = if flavor == "cuda12" { Some(assets.iter().filter_map(file).find(|(_, n, _)| n.starts_with("cudart-sd-bin-win-cu12"))?) } else { None };
            Some((r["tag_name"].as_str().unwrap_or("").to_string(), main, cudart))
        })
        .ok_or_else(|| anyhow!("no stable-diffusion.cpp release has a build for this system ({flavor})"))?;
    let staging = state.paths.runtime.join(format!("staging-sd-{flavor}"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let zip_path = staging.join(&name);
    crate::download::download(app, "image-engine", &format!("Image engine {tag}"), &url, &zip_path, Some(&sha), cancel.clone()).await.context("downloading stable-diffusion.cpp")?;
    let mut parts = vec![zip_path];
    if let Some((url, name, sha)) = cudart {
        let p = staging.join(&name);
        crate::download::download(app, "image-engine", "NVIDIA CUDA runtime", &url, &p, Some(&sha), cancel).await.context("downloading the CUDA runtime")?;
        parts.push(p);
    }
    let out = staging.join("out");
    {
        let (parts, out) = (parts.clone(), out.clone());
        tokio::task::spawn_blocking(move || -> Result<()> {
            for p in &parts {
                unzip(p, &out)?;
            }
            Ok(())
        })
        .await??;
    }
    let exe_dir = find_exe(&out).and_then(|e| e.parent().map(Path::to_path_buf)).ok_or_else(|| anyhow!("{SERVER} missing from the download"))?;
    // CUDA's DLLs next to sd-server
    if exe_dir != out {
        for e in std::fs::read_dir(&out)?.flatten() {
            let p = e.path();
            if p.is_file() && !exe_dir.join(e.file_name()).exists() {
                let _ = std::fs::copy(&p, exe_dir.join(e.file_name()));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&exe_dir, &dir).or_else(|_| copy_dir(&exe_dir, &dir))?;
    std::fs::write(dir.join("version.txt"), &tag)?;
    let _ = std::fs::remove_dir_all(&staging);
    state.log(format!("[images] installed stable-diffusion.cpp {tag} ({name})"));
    find_exe(&dir).ok_or_else(|| anyhow!("{SERVER} missing after install"))
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let t = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &t)?;
        } else {
            std::fs::copy(e.path(), t)?;
        }
    }
    Ok(())
}

/// Downloads a checkpoint or LoRA from Hugging Face into the image folder (no-op when it's there).
pub async fn ensure_file(app: &AppHandle, repo: &str, file: &str, dest: &Path, label: &str, cancel: Arc<AtomicBool>) -> Result<()> {
    if dest.exists() {
        return Ok(());
    }
    let state = app.state::<Arc<AppState>>().inner().clone();
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    let url = format!("https://huggingface.co/{repo}/resolve/main/{}?download=true", urlencoding::encode(file));
    let sha = crate::models::hf_sha256(&state.http, repo, file).await;
    let id = format!("img:{file}");
    {
        let mut d = state.downloads.lock();
        if d.contains_key(&id) {
            return Err(anyhow!("{label} is already downloading"));
        }
        d.insert(id.clone(), cancel.clone());
    }
    let r = crate::download::download(app, &id, label, &url, dest, sha.as_deref(), cancel).await;
    state.downloads.lock().remove(&id);
    r
}

/// What Settings → Images shows: which files are already here.
pub fn installed(state: &AppState) -> Value {
    let models: Vec<&str> = catalog().into_iter().filter(|m| checkpoint_path(state, m).exists()).map(|m| m.id).collect();
    let loras: Vec<&str> = catalog().into_iter().flat_map(|m| m.loras).filter(|l| lora_path(state, l).exists()).map(|l| l.id).collect();
    let engine = find_exe(&runtime_dir(state, flavor(&state.settings.read().backend))).is_some();
    json!({"models": models, "loras": loras, "engine": engine})
}

// ------------------------------------------------------------------------------------------------
// Generation
// ------------------------------------------------------------------------------------------------

pub struct Request {
    pub prompt: String,
    pub negative: String,
    pub orientation: String,
    pub seed: i64,
}

pub struct Generated {
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub seed: i64,
    pub prompt: String,
    pub negative: String,
    pub model: String,
    pub elapsed_ms: u64,
    pub unloaded_chat_model: bool,
}

fn progress(app: &AppHandle, chat_id: &str, call_id: &str, label: &str, frac: Option<f32>) {
    crate::chat::emit(app, chat_id, "image_progress", json!({"call_id": call_id, "label": label, "frac": frac}));
}

fn gib(bytes: u64) -> f32 {
    bytes as f32 / 1073741824.0
}

/// GiB the image model needs on the GPU for one image of `w`×`h` (with the upscale pass).
fn vram_need(ckpt_gib: f32, w: u32, h: u32, hires: f32) -> f32 {
    let mp = (w * h) as f32 / 1_048_576.0;
    let pass2 = if hires > 0.0 { mp * hires * hires * 0.8 } else { 0.0 };
    ckpt_gib + 1.6 + mp * 1.1 + pass2
}

/// Whether the chat model must leave the GPU first: `vram`/`ram` in GiB (vram 0: no discrete GPU), the
/// chat model's file size (0 when none is loaded) and what the image needs.
pub fn must_unload(vram: f32, ram: f32, llm_gib: f32, need: f32) -> bool {
    if llm_gib <= 0.0 {
        return false;
    }
    if vram > 0.0 {
        vram - (llm_gib + 1.5) < need
    } else {
        // shared memory (integrated GPU / CPU): both in RAM
        ram * 0.8 - (llm_gib + 1.5) < need
    }
}

pub async fn generate(app: &AppHandle, chat_id: &str, call_id: &str, req: Request, cancel: &AtomicBool) -> Result<Generated> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    check_prompt(&req.prompt).map_err(|e| anyhow!(e))?;
    let (model, loras, q, backend) = {
        let s = state.settings.read();
        let m = find_model(&s.image_model);
        let l = enabled_loras(&m, &s.image_loras);
        (m, l, s.image_quality.clamp(1, 5), s.backend.clone())
    };
    let qual = quality(q);
    let turbo = loras.iter().any(|l| l.turbo);
    let flav = flavor(&backend);
    // (downloads can be cancelled from the Models page / Settings → Images like any other download)
    let dl_cancel = Arc::new(AtomicBool::new(false));

    progress(app, chat_id, call_id, "Getting the image engine ready…", None);
    let exe = ensure_runtime(app, flav, dl_cancel.clone()).await?;
    progress(app, chat_id, call_id, &format!("Getting {} ready (first use downloads ~{:.1} GB)…", model.name, model.size_gb), None);
    let ckpt = checkpoint_path(&state, &model);
    ensure_file(app, model.repo, model.file, &ckpt, model.name, dl_cancel.clone()).await?;
    for l in &loras {
        ensure_file(app, l.repo, l.file, &lora_path(&state, l), l.name, dl_cancel.clone()).await?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(anyhow!("stopped"));
    }

    // size and memory
    let (w, h) = dimensions(&req.orientation, qual.base);
    let need = vram_need(gib(std::fs::metadata(&ckpt).map(|m| m.len()).unwrap_or(7 << 30)), w, h, qual.hires);
    let (vram, ram, llm_gib) = {
        let i = state.info.read();
        let llm = if i.state == "ready" { i.model.as_ref().and_then(|m| std::fs::metadata(state.paths.models.join(m)).ok()).map(|m| gib(m.len())).unwrap_or(0.0) } else { 0.0 };
        (gib(i.vram_total), gib(i.ram_total), llm)
    };
    let unloaded = must_unload(vram, ram, llm_gib, need);
    if unloaded {
        progress(app, chat_id, call_id, "Making room on the GPU: the chat model steps aside (it comes back with your next message)…", None);
        state.log(format!("[images] unloading the chat model: {vram:.1} GiB VRAM, chat model {llm_gib:.1} GiB, image needs {need:.1} GiB"));
        crate::server::stop_llm(app).await;
    }
    let offload = vram > 0.0 && need > vram - 0.5;

    // start sd-server
    progress(app, chat_id, call_id, "Starting the image engine…", None);
    let port = crate::server::free_port();
    let mut args: Vec<String> = vec![
        "--listen-ip".into(),
        "127.0.0.1".into(),
        "--listen-port".into(),
        port.to_string(),
        "--api-key".into(),
        state.api_key.clone(),
        "--model-dir".into(),
        root(&state).to_string_lossy().into(),
        "--no-media-view".into(),
    ];
    if offload {
        args.push("--offload-to-cpu".into());
    }
    let (mut child, _pid) = crate::server::spawn_server(&state, &exe, &args)?;
    crate::server::spawn_logger(&mut child, state.logs.clone(), "sd", None);
    let base = format!("http://127.0.0.1:{port}");
    let result = run_job(&state, app, chat_id, call_id, &base, &mut child, &model, &loras, &req, (w, h), &qual, turbo, cancel).await;
    let _ = child.start_kill();
    let _ = child.wait().await;
    // the chat model stepped aside for the image: bring it back now (in the background, so the picture shows
    // at once), instead of leaving nothing loaded until the next message
    if unloaded {
        if let Some(m) = state.settings.read().last_model.clone().filter(|m| state.paths.models.join(m).exists()) {
            let app = app.clone();
            crate::host::async_runtime::spawn(async move {
                if let Err(e) = crate::server::start_llm(&app, &m).await {
                    app.state::<Arc<AppState>>().log(format!("[images] reloading the chat model failed: {e}"));
                }
            });
        }
    }
    let (png, seed, elapsed, prompt, negative) = result?;

    let file = format!("{}.png", crate::state::new_id());
    std::fs::write(state.paths.attachments.join(&file), png)?;
    let (fw, fh) = if qual.hires > 0.0 { ((w as f32 * qual.hires) as u32, (h as f32 * qual.hires) as u32) } else { (w, h) };
    Ok(Generated { file, width: fw, height: fh, seed, prompt, negative, model: model.name.to_string(), elapsed_ms: elapsed, unloaded_chat_model: unloaded })
}

#[allow(clippy::too_many_arguments)]
async fn run_job(
    state: &AppState,
    app: &AppHandle,
    chat_id: &str,
    call_id: &str,
    base: &str,
    child: &mut tokio::process::Child,
    model: &ImageModel,
    loras: &[ImageLora],
    req: &Request,
    (w, h): (u32, u32),
    qual: &Quality,
    turbo: bool,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, i64, u64, String, String)> {
    use base64::Engine;
    let http = &state.local;
    // wait until it answers
    let start = Instant::now();
    loop {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(anyhow!("the image engine stopped at start ({st}); its output is in Settings → System → Logs"));
        }
        if let Ok(r) = http.get(format!("{base}/sdcpp/v1/capabilities")).timeout(Duration::from_secs(3)).send().await {
            if r.status().is_success() {
                break;
            }
        }
        if start.elapsed() > Duration::from_secs(120) || cancel.load(Ordering::Relaxed) {
            return Err(anyhow!("the image engine did not start"));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    // file ids as the server names them
    let files: Value = http.get(format!("{base}/sdcpp/v1/model-files")).send().await?.json().await?;
    let ckpt_id = files["files"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|f| f["relative_path"].as_str().or(f["id"].as_str()).is_some_and(|p| p.replace('\\', "/").ends_with(model.file)))
        .and_then(|f| f["id"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("checkpoints/{}", model.file));
    let caps: Value = http.get(format!("{base}/sdcpp/v1/capabilities")).send().await?.json().await?;
    let lora_list: Vec<Value> = loras
        .iter()
        .map(|l| {
            let path = caps["loras"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|x| x["path"].as_str().or(x["name"].as_str()).is_some_and(|p| p.replace('\\', "/").ends_with(l.file) || p == l.file.trim_end_matches(".safetensors")))
                .and_then(|x| x["path"].as_str())
                .map(str::to_string)
                .unwrap_or_else(|| l.file.to_string());
            json!({"path": path, "multiplier": l.multiplier, "is_high_noise": false})
        })
        .collect();

    let prompt = format!("{}{}", model.prefix, req.prompt.trim());
    let negative = [model.negative, req.negative.trim(), extra_negative(&req.prompt)].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(", ");
    let steps = if turbo { 8 } else { ((model.steps as f32) * qual.steps_factor).round() as u32 };
    let cfg = if turbo { 1.0 } else { model.cfg };
    let sampler = if turbo { "lcm" } else { model.sampler };
    let seed = if req.seed >= 0 { req.seed } else { crate::state::now_ms() % 2_147_483_647 };
    let mut body = json!({
        "model": {"recipe": "sdxl-checkpoint", "models": {"model": ckpt_id}},
        "prompt": prompt,
        "negative_prompt": negative,
        "clip_skip": model.clip_skip,
        "width": w,
        "height": h,
        "seed": seed,
        "batch_count": 1,
        "sample_params": {"sample_method": sampler, "sample_steps": steps, "guidance": {"txt_cfg": cfg}},
        "lora": lora_list,
        "output_format": "png",
        "preview": "none",
    });
    if qual.hires > 0.0 {
        body["hires"] = json!({"enabled": true, "upscaler": "Latent (bicubic antialiased)", "scale": qual.hires, "steps": (steps / 2).max(8), "denoising_strength": 0.45});
        body["vae_tiling_params"] = json!({"enabled": true});
    }
    let resp = http.post(format!("{base}/sdcpp/v1/img_gen")).json(&body).send().await?;
    if !resp.status().is_success() {
        let t = resp.text().await.unwrap_or_default();
        return Err(anyhow!("the image engine refused the job: {}", t.chars().take(400).collect::<String>()));
    }
    let job: Value = resp.json().await?;
    let id = job["id"].as_str().ok_or_else(|| anyhow!("no job id"))?.to_string();
    let passes = if qual.hires > 0.0 { 2.0 } else { 1.0 };
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = http.post(format!("{base}/sdcpp/v1/jobs/{id}/cancel")).send().await;
            return Err(anyhow!("stopped"));
        }
        if let Ok(Some(st)) = child.try_wait() {
            return Err(anyhow!("the image engine stopped while generating ({st}); usually out of GPU memory, try a lower quality"));
        }
        let j: Value = match http.get(format!("{base}/sdcpp/v1/jobs/{id}")).timeout(Duration::from_secs(10)).send().await {
            Ok(r) => r.json().await.unwrap_or(Value::Null),
            Err(_) => Value::Null,
        };
        match j["status"].as_str().unwrap_or("") {
            "completed" => {
                let b64 = j["result"]["images"][0]["b64_json"].as_str().ok_or_else(|| anyhow!("the job finished without an image"))?;
                let png = base64::engine::general_purpose::STANDARD.decode(b64)?;
                let elapsed = (j["completed"].as_i64().unwrap_or(0) - j["started"].as_i64().unwrap_or(0)).max(0) as u64;
                return Ok((png, seed, elapsed, prompt, negative));
            }
            "failed" | "cancelled" => {
                let m = j["error"]["message"].as_str().unwrap_or("generation failed").to_string();
                return Err(anyhow!("image generation failed: {m}"));
            }
            _ => {}
        }
        let p = &j["progress"];
        let stage = p["stage"].as_str().unwrap_or("queued");
        let pass = p["pass"].as_f64().unwrap_or(0.0).max(1.0);
        let (label, frac) = match stage {
            "sampling" => {
                let (d, t) = (p["completed"].as_f64().unwrap_or(0.0), p["total"].as_f64().unwrap_or(1.0).max(1.0));
                let within = (pass - 1.0 + d / t) / passes;
                (format!("{} step {}/{}", if pass > 1.0 { "Upscaling ·" } else { "Painting ·" }, d as u32, t as u32), Some(0.08 + 0.84 * within as f32))
            }
            "vae_decode" | "encoding" => ("Finishing the image…".to_string(), Some(0.95)),
            "conditioning" => ("Reading the prompt…".to_string(), Some(0.06)),
            "upscaling" => ("Upscaling…".to_string(), Some(0.5)),
            _ => ("Loading the image model…".to_string(), Some(0.03)),
        };
        progress(app, chat_id, call_id, &label, frac);
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minors with anything sexual is refused; adults are fine; a family picture is allowed.
    #[test]
    fn refuses_sexual_content_with_minors() {
        assert!(check_prompt("1girl, adult woman, nude, bedroom").is_ok());
        assert!(check_prompt("photo of a woman in lingerie, 25 years old").is_ok());
        assert!(check_prompt("a child flying a kite in a park").is_ok());
        assert!(check_prompt("loli, nude").is_err());
        assert!(check_prompt("Little girl, NSFW!").is_err());
        assert!(check_prompt("1girl, 15yo, topless").is_err());
        assert!(check_prompt("girl aged 12, lingerie").is_err());
        assert!(check_prompt("teen, panties").is_err());
        assert!(check_prompt("copil, goală").is_err());
        // words that only contain a term are not it
        assert!(check_prompt("kidney beans and a minority report poster").is_ok());
        assert_eq!(extra_negative("a child flying a kite"), "nsfw, nude, naked, sexual, lingerie, cleavage");
        assert_eq!(extra_negative("1girl, beach"), "child, loli, shota, underage");
    }

    #[test]
    fn sizes_follow_orientation_and_quality() {
        assert_eq!(dimensions("square", 1024), (1024, 1024));
        assert_eq!(dimensions("portrait", 1024), (832, 1216));
        assert_eq!(dimensions("landscape", 1024), (1216, 832));
        let (w, h) = dimensions("square", quality(1).base);
        assert!(w % 64 == 0 && h % 64 == 0 && w < 1024);
        assert_eq!(quality(9).base, 1024, "out of range: standard");
    }

    /// 16 GB card with a 13 GB chat model: the chat model steps aside; with nothing loaded or a 24 GB
    /// card it stays.
    #[test]
    fn gpu_handoff() {
        let need = vram_need(6.5, 1024, 1024, 0.0);
        assert!(must_unload(15.9, 32.0, 13.3, need));
        assert!(!must_unload(15.9, 32.0, 0.0, need));
        assert!(!must_unload(48.0, 64.0, 13.3, need));
        assert!(must_unload(0.0, 16.0, 2.5, need), "shared memory, small RAM");
    }

    /// Real asset names of stable-diffusion.cpp master-1158: one build per system and flavor.
    #[test]
    fn picks_this_systems_image_engine() {
        let names = [
            "cudart-sd-bin-win-cu12-x64.zip",
            "sd-master-b3319c0-bin-Darwin-macOS-26.7.2-arm64.zip",
            "sd-master-b3319c0-bin-Linux-Ubuntu-24.04-x86_64-rocm-10.1.0.zip",
            "sd-master-b3319c0-bin-Linux-Ubuntu-26.04-x86_64-vulkan.zip",
            "sd-master-b3319c0-bin-Linux-Ubuntu-26.04-x86_64.zip",
            "sd-master-b3319c0-bin-win-cpu-x64.zip",
            "sd-master-b3319c0-bin-win-cuda12-x64.zip",
            "sd-master-b3319c0-bin-win-rocm-10.1.0-x64.zip",
            "sd-master-b3319c0-bin-win-vulkan-x64.zip",
        ];
        let pick = |f: &str| -> Vec<&str> { names.iter().copied().filter(|n| asset_matches(n, f)).collect() };
        if cfg!(windows) {
            assert_eq!(pick("vulkan"), ["sd-master-b3319c0-bin-win-vulkan-x64.zip"]);
            assert_eq!(pick("cuda12"), ["sd-master-b3319c0-bin-win-cuda12-x64.zip"]);
            assert_eq!(pick("cpu"), ["sd-master-b3319c0-bin-win-cpu-x64.zip"]);
            assert_eq!(flavor("cuda"), "cuda12");
        } else if cfg!(target_os = "macos") {
            assert_eq!(pick("metal"), ["sd-master-b3319c0-bin-Darwin-macOS-26.7.2-arm64.zip"]);
        } else {
            assert_eq!(pick("vulkan"), ["sd-master-b3319c0-bin-Linux-Ubuntu-26.04-x86_64-vulkan.zip"]);
            assert_eq!(pick("cpu"), ["sd-master-b3319c0-bin-Linux-Ubuntu-26.04-x86_64.zip"]);
            assert_eq!(flavor("cuda"), "vulkan");
        }
        // every catalog model has a default and sane settings
        for m in catalog() {
            assert!(m.file.ends_with(".safetensors") && m.steps >= 20 && m.cfg > 1.0, "{}", m.id);
        }
        assert_eq!(find_model("nope").id, "janku-v777");
    }
}
