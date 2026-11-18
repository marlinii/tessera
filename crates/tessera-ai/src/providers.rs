//! The model providers an owner can sign in to and use as a brain.
//!
//! Almost every provider speaks one of two dialects (see `service`), so a
//! provider here is an address, a dialect, and where its keys are made —
//! nothing more. That is also why the list is not a wall: a provider that
//! is not on it is added by its address under "Another service", and works
//! the same.
//!
//! Signing in is the provider's own API key, checked with the provider
//! ([`crate::Service::models`]) before anything is kept. Nothing here uses
//! a chat subscription's login: providers do not offer those to other
//! programs.

use serde::Serialize;
use tessera_core::ServiceApi;

/// A provider, as the Brains screen offers it.
#[derive(Clone, Debug, Serialize)]
pub struct Provider {
    /// Its id.
    pub id: &'static str,
    /// Its name.
    pub name: &'static str,
    /// The dialect it speaks.
    pub api: ServiceApi,
    /// Its address. `{…}` marks a part the owner fills in.
    pub endpoint: &'static str,
    /// Whether it needs a key.
    pub key: bool,
    /// Where its keys are made.
    pub key_page: &'static str,
    /// A model to suggest, when there is an obvious one.
    pub model: &'static str,
    /// Anything the owner should know first.
    pub note: &'static str,
}

const fn openai(
    id: &'static str,
    name: &'static str,
    endpoint: &'static str,
    key_page: &'static str,
    note: &'static str,
) -> Provider {
    Provider {
        id,
        name,
        api: ServiceApi::Openai,
        endpoint,
        key: true,
        key_page,
        model: "",
        note,
    }
}

const fn here(
    id: &'static str,
    name: &'static str,
    endpoint: &'static str,
    note: &'static str,
) -> Provider {
    Provider {
        id,
        name,
        api: ServiceApi::Openai,
        endpoint,
        key: false,
        key_page: "",
        model: "",
        note,
    }
}

/// Every provider offered: the ones that run on this computer first.
pub fn providers() -> Vec<Provider> {
    vec![
        here("llamacpp", "llama.cpp on this computer", "http://127.0.0.1:8080/v1", ""),
        here("lmstudio", "LM Studio on this computer", "http://127.0.0.1:1234/v1", ""),
        here(
            "ollama",
            "Ollama on this computer",
            "http://127.0.0.1:11434/v1",
            "For Ollama Cloud, run `ollama signin` once; its cloud models then work here, with no key kept in Tessera. A model whose name ends in “cloud” runs on Ollama’s servers, not on this computer — Tessera checks, and warns before any photo goes. Ollama retires cloud models as newer ones arrive: a retired one is marked, with what Ollama says to use instead.",
        ),
        here("jan", "Jan on this computer", "http://127.0.0.1:1337/v1", ""),
        Provider {
            id: "claude-plan",
            name: "Claude plan (Pro / Max) — through Claude Code on this computer",
            api: ServiceApi::App,
            endpoint: "claude-code",
            key: false,
            key_page: "https://claude.com/product/claude-code",
            model: "",
            note: "Needs Anthropic’s Claude Code app installed. You sign in here, into a store only Tessera uses — separate from any sign-in you have in Claude Code yourself — and Tessera never sees your password. Each photo is handed to the app inside a sandbox where it can see that one picture and nothing else of yours. Anthropic counts this against your plan’s allowance for programs, which a large library can use up. Photos go to Anthropic.",
        },
        Provider {
            id: "chatgpt-plan",
            name: "ChatGPT plan (Plus / Pro) — through Codex on this computer",
            api: ServiceApi::App,
            endpoint: "codex",
            key: false,
            key_page: "https://developers.openai.com/codex/cli",
            model: "",
            note: "Needs OpenAI’s Codex app installed. You sign in with ChatGPT here, into a store only Tessera uses — separate from any sign-in you have in Codex yourself — and Tessera never sees your password. Each photo is handed to the app inside a sandbox where it can see that one picture and nothing else of yours. It draws on your plan’s Codex allowance. Photos go to OpenAI.",
        },
        Provider {
            id: "anthropic",
            name: "Anthropic (Claude)",
            api: ServiceApi::Anthropic,
            endpoint: "https://api.anthropic.com",
            key: true,
            key_page: "https://console.anthropic.com/settings/keys",
            model: "claude-opus-5-5",
            note: "",
        },
        openai("openai", "OpenAI", "https://api.openai.com/v1", "https://platform.openai.com/api-keys", ""),
        openai(
            "google",
            "Google (Gemini)",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "https://aistudio.google.com/apikey",
            "By API key only: Google’s terms do not let other programs use a Gemini subscription sign-in, and it suspends accounts for it.",
        ),
        openai("xai", "xAI (Grok)", "https://api.x.ai/v1", "https://console.x.ai", ""),
        openai("mistral", "Mistral", "https://api.mistral.ai/v1", "https://console.mistral.ai/api-keys", ""),
        openai("groq", "Groq", "https://api.groq.com/openai/v1", "https://console.groq.com/keys", ""),
        openai(
            "openrouter",
            "OpenRouter",
            "https://openrouter.ai/api/v1",
            "https://openrouter.ai/keys",
            "Passes photos on to whichever provider runs the model you pick.",
        ),
        openai("together", "Together AI", "https://api.together.xyz/v1", "https://api.together.ai/settings/api-keys", ""),
        openai(
            "fireworks",
            "Fireworks AI",
            "https://api.fireworks.ai/inference/v1",
            "https://fireworks.ai/account/api-keys",
            "",
        ),
        openai("deepinfra", "DeepInfra", "https://api.deepinfra.com/v1/openai", "https://deepinfra.com/dash/api_keys", ""),
        openai(
            "huggingface",
            "Hugging Face",
            "https://router.huggingface.co/v1",
            "https://huggingface.co/settings/tokens",
            "Passes photos on to whichever provider runs the model you pick.",
        ),
        openai("nvidia", "NVIDIA", "https://integrate.api.nvidia.com/v1", "https://build.nvidia.com", ""),
        openai("cohere", "Cohere", "https://api.cohere.ai/compatibility/v1", "https://dashboard.cohere.com/api-keys", ""),
        openai(
            "perplexity",
            "Perplexity",
            "https://api.perplexity.ai",
            "https://www.perplexity.ai/settings/api",
            "Does not list its models: type the model’s name.",
        ),
        openai("cerebras", "Cerebras", "https://api.cerebras.ai/v1", "https://cloud.cerebras.ai", ""),
        openai("sambanova", "SambaNova", "https://api.sambanova.ai/v1", "https://cloud.sambanova.ai/apis", ""),
        openai("novita", "Novita AI", "https://api.novita.ai/v3/openai", "https://novita.ai/settings/key-management", ""),
        openai("nebius", "Nebius", "https://api.studio.nebius.com/v1", "https://studio.nebius.com/settings/api-keys", ""),
        openai(
            "alibaba",
            "Alibaba Cloud (Qwen)",
            "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
            "https://bailian.console.alibabacloud.com",
            "",
        ),
        openai("moonshot", "Moonshot (Kimi)", "https://api.moonshot.ai/v1", "https://platform.moonshot.ai/console/api-keys", ""),
        openai("zai", "Z.ai (GLM)", "https://api.z.ai/api/paas/v4", "https://z.ai/manage-apikey/apikey-list", ""),
        openai("deepseek", "DeepSeek", "https://api.deepseek.com/v1", "https://platform.deepseek.com/api_keys", ""),
        openai(
            "ollama-cloud",
            "Ollama Cloud — with an API key, without Ollama installed",
            "https://ollama.com/v1",
            "https://ollama.com/settings/keys",
            "Make a key at ollama.com/settings/keys and give it only to Tessera, so you can revoke it alone — Ollama’s keys do not expire. With Ollama installed, signing in to it (`ollama signin`) and choosing “Ollama on this computer” needs no key at all. Models here have no “-cloud” in their names.",
        ),
        openai(
            "azure",
            "Microsoft Azure OpenAI / Foundry",
            "https://{your-resource}.openai.azure.com/openai/v1",
            "https://portal.azure.com",
            "Put your resource’s name in the address. The model is your deployment’s name.",
        ),
        openai(
            "bedrock",
            "Amazon Bedrock",
            "https://bedrock-runtime.{region}.amazonaws.com/openai/v1",
            "https://console.aws.amazon.com/bedrock",
            "Put your region in the address, use a Bedrock API key, and type the model’s name.",
        ),
        Provider {
            id: "other",
            name: "Another service (OpenAI-compatible)",
            api: ServiceApi::Openai,
            endpoint: "",
            key: false,
            key_page: "",
            model: "",
            note: "Any server that answers …/chat/completions: give its address.",
        },
        Provider {
            id: "other-anthropic",
            name: "Another service (Anthropic-compatible)",
            api: ServiceApi::Anthropic,
            endpoint: "",
            key: false,
            key_page: "",
            model: "",
            note: "Any server that answers …/v1/messages: give its address.",
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_has_a_usable_address_and_one_id() {
        let all = providers();
        let mut ids: Vec<&str> = all.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
        for p in &all {
            if p.endpoint.is_empty() || p.api == ServiceApi::App {
                continue;
            }
            let filled = p
                .endpoint
                .replace("{your-resource}", "x")
                .replace("{region}", "us-east-1");
            let url = url::Url::parse(&filled).unwrap_or_else(|e| panic!("{}: {e}", p.id));
            // Off this computer, only ever over TLS.
            let local = crate::service::host_locality(url.host_str().unwrap())
                == tessera_core::Locality::ThisComputer;
            assert_eq!(
                url.scheme(),
                if local { "http" } else { "https" },
                "{}",
                p.id
            );
            assert_eq!(
                p.key, !local,
                "{}: a key off this computer, none on it",
                p.id
            );
            assert!(!p.endpoint.ends_with('/'), "{}", p.id);
        }
    }
}
