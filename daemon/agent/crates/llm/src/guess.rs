use dome_core::Result;
use serde_json::{Value, json};

fn lead_in(prompt: &str, lead: &str) -> String {
    let p = prompt.trim_end();
    let p = p.strip_suffix("<think>").unwrap_or(prompt);
    format!("{p}{}{lead}", if p.trim_end().ends_with("</think>") { "" } else { "<think>\n\n</think>\n\n" })
}

fn sure(r: &Value) -> f64 {
    let p: Vec<f64> = r["completion_probabilities"].as_array().into_iter().flatten().filter_map(|t| t["logprob"].as_f64()).collect();
    if p.is_empty() { 0.0 } else { p.iter().sum::<f64>().exp() }
}

pub async fn ask(web: &reqwest::Client, url: &str, sys: &str, text: &str, lead: &str) -> Result<(String, f64)> {
    let root = url.trim_end_matches('/').trim_end_matches("/v1");
    let post = async |path: &str, b: &Value| -> Result<Value> { Ok(serde_json::from_slice(&web.post(format!("{root}{path}")).header("content-type", "application/json").body(b.to_string()).send().await?.error_for_status()?.bytes().await?)?) };
    let p = post("/apply-template", &json!({"messages": [{"role": "system", "content": sys}, {"role": "user", "content": text}]})).await?;
    let prompt = lead_in(p["prompt"].as_str().ok_or_else(|| anyhow::anyhow!("no prompt"))?, lead);
    let r = post("/completion", &json!({"prompt": prompt, "n_predict": 16, "n_probs": 1, "temperature": 0, "cache_prompt": true, "id_slot": 1, "stop": ["\""]})).await?;
    anyhow::ensure!(r["stop_type"] == "word", "no end");
    Ok((r["content"].as_str().unwrap_or("").into(), sure(&r)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lead_follows_an_empty_thought() {
        assert_eq!(lead_in("a<think>\n", "Next"), "a<think>\n\n</think>\n\nNext");
        assert_eq!(lead_in("a", "Next"), "a<think>\n\n</think>\n\nNext");
        assert_eq!(lead_in("a<think>\n\n</think>\n\n", "Next"), "a<think>\n\n</think>\n\nNext");
    }

    #[test]
    fn sureness_is_the_product() {
        let r = json!({"completion_probabilities": [{"logprob": 0.5f64.ln()}, {"logprob": 0.5f64.ln()}]});
        assert!((sure(&r) - 0.25).abs() < 1e-9 && sure(&json!({})) == 0.0);
    }
}
