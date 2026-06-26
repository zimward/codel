use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
struct CompletionRequest {
    model: String,
    prompt: String,
    max_tokens: Option<u32>,
    temperature: Option<f32>,
    stop: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    text: String,
    index: u32,
    logprobs: Option<()>,
    finish_reason: String,
}

#[derive(Debug, Deserialize)]
struct CompletionResponse {
    id: String,
    object: String,
    created: u64,
    model: String,
    choices: Vec<Choice>,
    usage: Usage,
}

#[derive(Debug, Deserialize)]
#[allow(clippy::struct_field_names)]
struct Usage {
    prompt_tokens: u32,
    completion_tokens: Option<u32>,
    total_tokens: u32,
}

pub async fn complete(
    url: &str,
    prompt: &str,
    api_key: Option<&str>,
    model: &str,
    max_tokens: u32,
) -> Result<String> {
    let client = reqwest::Client::new();
    println!("prompt {prompt}");
    let request = CompletionRequest {
        model: model.to_string(),
        prompt: prompt.to_string(),
        max_tokens: Some(max_tokens),
        temperature: Some(0.1),
        stop: None,
    };

    let mut request_builder = client.post(format!("{url}/v1/completions")).json(&request);

    if let Some(key) = api_key {
        request_builder = request_builder.header("Authorization", format!("Bearer {key}"));
    }

    let response = request_builder.send().await?;

    if !response.status().is_success() {
        let error_text = response.text().await?;
        return Err(anyhow::anyhow!("OpenAI API error: {error_text}"));
    }
    let json: CompletionResponse = response.json().await?;

    json.choices.first().map_or_else(
        || Err(anyhow::anyhow!("No completion returned")),
        |choice| Ok(choice.text.clone()),
    )
}

pub async fn fim_prompt(
    filename: &str,
    pre: &str,
    suf: &str,
    url: &str,
    api_key: Option<&str>,
    model: &str,
    max_tokens: u32,
) -> Result<String> {
    let prompt = format!("<|repo_name|>{filename}<|fim_prefix|>{pre}<|fim_suffix|>{suf}<fim_middle>");
    complete(url, &prompt, api_key, model, max_tokens).await
}
