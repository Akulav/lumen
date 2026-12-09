//! Will a model run well here? Sized against the GPUs llama-server will use (`LlmInfo.vram_total`: every
//! discrete card together, since `--fit` spreads layers over them) and the installed RAM. `--fit` itself then
//! offloads as many layers as the free VRAM holds when the model is loaded.

use crate::models::CatalogEntry;
use crate::state::LlmInfo;

const GIB: f64 = 1_073_741_824.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// fits in VRAM: fast
    Gpu,
    /// no usable GPU, but small enough for the processor
    Cpu,
    /// part of it in RAM, still fine (MoE, or only a little spills)
    Offload,
    /// runs, slowly
    Slow,
    /// doesn't fit at all
    Big,
    /// the hardware isn't known yet
    Unknown,
}

impl Fit {
    pub fn label(self) -> &'static str {
        match self {
            Fit::Gpu => "Runs on your GPU",
            Fit::Cpu => "Runs on the CPU",
            Fit::Offload => "GPU + RAM, good",
            Fit::Slow => "Runs slowly",
            Fit::Big => "Too big for this PC",
            Fit::Unknown => "",
        }
    }

    pub fn good(self) -> Option<bool> {
        match self {
            Fit::Gpu | Fit::Cpu => Some(true),
            Fit::Offload | Fit::Slow => None,
            Fit::Big => Some(false),
            Fit::Unknown => None,
        }
    }
}

/// A mixture-of-experts GGUF, from its name (Qwen3.6-35B-A3B, …-MoE-…).
pub fn is_moe(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("moe") || regex::Regex::new(r"(?i)[-_.]a\d+(\.\d+)?b\b").map(|r| r.is_match(name)).unwrap_or(false)
}

pub fn model_fit(size_gb: f64, moe: bool, info: &LlmInfo, backend: &str) -> Fit {
    let vram = if backend == "cpu" { 0.0 } else { info.vram_total as f64 / GIB };
    let ram = info.ram_total as f64 / GIB;
    if vram == 0.0 && ram == 0.0 {
        return Fit::Unknown;
    }
    let need = size_gb + 1.6; // + context and compute buffers
    let ram_room = ram * 0.6; // the OS and other programs keep the rest
    if vram > 0.0 && need <= vram {
        return Fit::Gpu;
    }
    if ram > 0.0 && need > vram + ram_room {
        return Fit::Big;
    }
    if vram > 0.0 {
        return if moe || size_gb - vram < size_gb * 0.25 { Fit::Offload } else { Fit::Slow };
    }
    // no discrete GPU: the processor (an integrated GPU helps the prompt, not the speed of the reply)
    if (if moe { 3.0 } else { size_gb }) <= 4.0 {
        Fit::Cpu
    } else {
        Fit::Slow
    }
}

/// The catalog's best model (it is ordered best quality first) that runs well here; None until the hardware
/// is known. A GPU wants the best one that fits in VRAM; without one, the best that runs on the CPU at a
/// usable speed; failing both, the smallest that fits at all. Uncensored models are never picked for the user.
pub fn recommend<'a>(catalog: &'a [CatalogEntry], info: &LlmInfo, backend: &str) -> Option<&'a CatalogEntry> {
    let catalog: Vec<&CatalogEntry> = catalog.iter().filter(|c| !c.uncensored).collect();
    if !info.hw_checked || catalog.is_empty() {
        return None;
    }
    let fit = |c: &CatalogEntry| model_fit(c.size_gb as f64, c.moe, info, backend);
    catalog
        .iter()
        .find(|c| fit(c) == Fit::Gpu)
        .or_else(|| catalog.iter().find(|c| fit(c) == Fit::Cpu))
        .or_else(|| catalog.iter().find(|c| fit(c) == Fit::Offload))
        .or_else(|| catalog.iter().rev().find(|c| fit(c) != Fit::Big))
        .or(catalog.last())
        .copied()
}

/// "AMD Radeon RX 7800 XT · 16 GB VRAM · 32 GB RAM", or that models run on the processor.
pub fn hardware_line(info: &LlmInfo, backend: &str) -> String {
    if !info.hw_checked {
        return "Checking your hardware…".into();
    }
    let ram = if info.ram_total > 0 { format!(" · {} RAM", super::widgets::fmt_bytes(info.ram_total)) } else { String::new() };
    if info.vram_total > 0 && backend != "cpu" {
        return format!("{} · {} VRAM{ram}", info.gpu_name, super::widgets::fmt_bytes(info.vram_total));
    }
    if info.gpu_integrated {
        format!("{} · integrated GPU (shares RAM){ram}", info.gpu_name)
    } else {
        format!("No GPU llama.cpp can use: the processor runs models{ram}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(vram_gb: u64, ram_gb: u64) -> LlmInfo {
        LlmInfo { vram_total: vram_gb << 30, ram_total: ram_gb << 30, hw_checked: true, ..Default::default() }
    }

    #[test]
    fn fit_follows_the_hardware() {
        let gpu16 = info(16, 32);
        assert_eq!(model_fit(12.0, false, &gpu16, "vulkan"), Fit::Gpu);
        assert_eq!(model_fit(16.35, false, &gpu16, "vulkan"), Fit::Offload, "spills a little");
        assert_eq!(model_fit(20.0, true, &gpu16, "vulkan"), Fit::Offload, "MoE in RAM is fine");
        assert_eq!(model_fit(26.0, false, &gpu16, "vulkan"), Fit::Slow);
        assert_eq!(model_fit(40.0, false, &gpu16, "vulkan"), Fit::Big);
        assert_eq!(model_fit(12.0, false, &gpu16, "cpu"), Fit::Slow, "the CPU backend ignores the card");
        assert_eq!(model_fit(3.0, false, &info(0, 16), "vulkan"), Fit::Cpu);
        assert_eq!(model_fit(3.0, false, &LlmInfo::default(), "vulkan"), Fit::Unknown);
        // two 12 GB cards hold what one 24 GB card does
        assert_eq!(model_fit(20.0, false, &info(24, 32), "cuda"), Fit::Gpu);
    }

    #[test]
    fn recommends_from_the_catalog() {
        let cat = crate::models::catalog();
        assert!(recommend(&cat, &LlmInfo::default(), "vulkan").is_none(), "waits for the hardware");
        let big = recommend(&cat, &info(24, 64), "cuda").unwrap();
        let small = recommend(&cat, &info(0, 8), "vulkan").unwrap();
        assert!(big.size_gb > small.size_gb);
        assert_eq!(model_fit(big.size_gb as f64, big.moe, &info(24, 64), "cuda"), Fit::Gpu);
        assert!(!recommend(&cat, &info(48, 128), "cuda").unwrap().uncensored, "never recommends an uncensored model");
        // a 16 GB Mac: Metal lets the GPU use about two thirds of the memory
        let mac16 = LlmInfo { vram_total: 10_922 << 20, ram_total: 16 << 30, hw_checked: true, ..Default::default() };
        assert_eq!(recommend(&cat, &mac16, "metal").unwrap().id, "gemma4-12b-q5kxl");
        assert!(is_moe("Qwen3.6-35B-A3B-Q4_K_M.gguf") && is_moe("x-MoE-y.gguf") && !is_moe("gemma-3-12b.gguf"));
    }
}
