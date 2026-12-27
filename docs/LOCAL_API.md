# Lumen's local API

Lumen can lend its models to other programs: editor plugins, scripts, chat apps on your phone. It speaks the **OpenAI
protocol** (and Anthropic's Messages API), so most programs that let you set a custom server work without changes.
Everything runs on your computer.

**Contents**

- [Quick start](#quick-start)
- [Settings](#settings) · [Address](#address) · [Key](#key) · [Other devices](#other-devices) · [Connecting an app](#connecting-an-app)
- [All endpoints](#all-endpoints) · [How models are chosen and loaded](#how-models-are-chosen-and-loaded)
- [Models](#models) · [Chat completions](#chat-completions) · [Responses](#responses) · [Text completions](#text-completions) · [Embeddings](#embeddings) · [Images](#images) · [Anthropic messages](#anthropic-messages) · [Health](#health)
- [Errors](#errors) · [Limits](#limits) · [What is not supported](#what-is-not-supported)
- [The web page's own endpoints](#the-web-pages-own-endpoints)
- [Troubleshooting](#troubleshooting) · [Security](#security)

## Quick start

1. In Lumen, open **Settings → Phone & API** and turn on **Enable the local API**.
2. If you type an **API key** there, click **Save changes**. On this computer alone, a key is optional.
3. Try it (leave the `Authorization` line out when you have no key):

```sh
curl http://127.0.0.1:1235/v1/chat/completions \
  -H "Authorization: Bearer YOUR_KEY" \
  -H "Content-Type: application/json" \
  -d '{"messages": [{"role": "user", "content": "Say hello in five words."}]}'
```

In PowerShell:

```powershell
$body = @{ messages = @(@{ role = 'user'; content = 'Say hello in five words.' }) } | ConvertTo-Json -Depth 5
$r = Invoke-RestMethod http://127.0.0.1:1235/v1/chat/completions -Method Post -Body $body -ContentType 'application/json' -Headers @{ Authorization = 'Bearer YOUR_KEY' }
$r.choices[0].message.content
```

With OpenAI's Python library (`pip install openai`):

```python
from openai import OpenAI

client = OpenAI(base_url="http://127.0.0.1:1235/v1", api_key="YOUR_KEY", timeout=600)

answer = client.chat.completions.create(
    model="any",  # an installed model's name, or anything else for the loaded one
    messages=[{"role": "user", "content": "Say hello in five words."}],
)
print(answer.choices[0].message.content)
```

The library insists on a key: without one in Lumen, pass any text. The later Python examples use this `client`.

The model doesn't have to be loaded first. The first request loads it, which can take a minute with a big model.

## Settings

All in **Settings → Phone & API**. The API is **off** until you turn it on.

| Setting | Default | In `LumenData/data/settings.json` | Meaning |
|---|---|---|---|
| Enable the local API | off | `api_enabled` | Listens at all |
| Port | `1235` | `api_port` | 1024 to 65535; applies with **Save changes** |
| API key | empty | `api_key` | Required from every program once it is set; applies with **Save changes** |
| Allow other devices on the network | off | `api_lan` | Listens on every network interface instead of only `127.0.0.1`; needs a key |

A change takes effect at once, without restarting Lumen. Change them in the window: Lumen overwrites the file while it runs.

## Address

```
http://127.0.0.1:1235/v1
```

- `/v1` is optional: `/chat/completions` and `/v1/chat/completions` are the same. So is `/v1/v1/chat/completions`, because
  some programs add `/v1` to an address that already has it.
- Query strings are ignored.
- The same port answers **http and https**. The https certificate is made by Lumen itself, so programs refuse it unless
  they can be told to trust it. Give programs the `http://` address.

## Key

Send the key from Settings in one of these headers:

```
Authorization: Bearer YOUR_KEY
x-api-key: YOUR_KEY
api-key: YOUR_KEY
```

A missing or wrong key gets `401`. Without a key in Settings, requests need none (then only this computer can connect).

## Other devices

1. Turn on **Use Lumen from other devices** at the top of the page. It creates a key if you have none, and turns on the
   API and its network access.
2. **Windows:** if the page says that the firewall is blocking your devices, click **Allow Lumen in the firewall** and
   accept the administrator prompt. The rule covers only Lumen, and only devices on your own network.
   **Linux:** open the port yourself, for example `sudo ufw allow 1235/tcp`.
3. Use the address shown under **Connect an app**: `http://<this computer's address>:1235/v1`.

Away from home, use a private network such as Tailscale. Don't forward the port on your router.

## Connecting an app

Look in the app for "OpenAI-compatible", "custom backend", "custom server" or "LM Studio". Then fill in:

| The app asks for | Enter |
|---|---|
| Base URL, endpoint, server | `http://<address>:1235/v1` (if that fails, try it without `/v1`) |
| API key, token | The key from Settings |
| Model | A name from the app's list, or type anything to use the loaded model |

**Connect an app** in Settings has the address and the key with copy buttons, and each as a QR code that holds just that
text. The QR code further up, under *Lumen in your browser*, is something else: it opens Lumen's web page from the phone's camera.

The same section shows the **last request**: who asked, for what, and how it went. If it shows nothing after you tried,
the app never reached Lumen.

## All endpoints

| Method | Path | Purpose |
|---|---|---|
| `GET` | [`/v1/models`](#models) | The installed models |
| `GET` | [`/v1/models/{id}`](#models) | One model |
| `POST` | [`/v1/chat/completions`](#chat-completions) | Chat, with streaming, tools, pictures and JSON output |
| `POST` | [`/v1/responses`](#responses) | OpenAI's Responses API |
| `POST` | [`/v1/completions`](#text-completions) | Continue a text |
| `POST` | [`/v1/embeddings`](#embeddings) | Vectors for search |
| `POST` | [`/v1/images/generations`](#images) | Make pictures |
| `POST` | [`/v1/messages`](#anthropic-messages) | Anthropic's Messages API |
| `POST` | [`/v1/messages/count_tokens`](#anthropic-messages) | Count the tokens of such a request |
| `GET` | [`/health`](#health), `/v1` | Is Lumen there? |
| `GET` | `/` | Lumen's web page |
| | [`/lumen/…`](#the-web-pages-own-endpoints) | What the web page uses |

Models, images and health are answered by Lumen. The others are passed on to **llama.cpp's server**, so its extra fields
work too, and details can change when you update the engine. Its own documentation:
[llama.cpp server](https://github.com/ggml-org/llama.cpp/tree/master/tools/server).

## How models are chosen and loaded

`model` in the request decides:

| `model` | What happens |
|---|---|
| The loaded model | It answers |
| Another installed model | Lumen switches to it first. `409` while a reply is running, in Lumen or for another program |
| Unknown (`gpt-4o`), empty or missing | The loaded model answers. If none is loaded, Lumen loads the last one you used |

- A name matches without regard to case, with or without `.gguf`, and with or without a folder in front:
  `Qwen3-8B-Q4_K_M.gguf`, `qwen3-8b-q4_k_m` and `lumen/Qwen3-8B-Q4_K_M` are the same model.
- Switching changes the model in Lumen's window too. There is one chat model in memory at a time.
- One request runs at a time per model. More requests wait their turn, also behind replies in Lumen's own chats.
- **While a model loads**, a request with `"stream": true` gets a comment line (`: loading the model`) every 5 seconds, so
  that programs don't give up. Client libraries skip such lines. Without `stream` the connection is silent until the
  answer, so set a long timeout (10 minutes is safe).
- If you use *Idle unload*, API requests count as use. The next request loads the model again.
- Lumen's own chat settings (temperature, custom instructions, assistants, web search, project files) do **not** apply
  here. The program sends its own instructions and settings.

## Models

`GET /v1/models` lists every installed chat model. The loaded one, or else the last used one, comes first. It loads nothing.

```sh
curl http://127.0.0.1:1235/v1/models -H "Authorization: Bearer YOUR_KEY"
```

```json
{
  "object": "list",
  "data": [
    {"id": "Qwen3-8B-Q4_K_M.gguf", "object": "model", "owned_by": "lumen", "created": 1798132596}
  ]
}
```

`created` is when the file was last changed, in seconds since 1970. `GET /v1/models/{id}` returns one entry, or `404`.
The embedding model and the image models are not listed.

## Chat completions

`POST /v1/chat/completions`

Common fields:

| Field | Type | Meaning |
|---|---|---|
| `messages` | list, **required** | `{"role": "system" \| "user" \| "assistant" \| "tool", "content": …}` |
| `model` | text | See [above](#how-models-are-chosen-and-loaded) |
| `stream` | true / false | Send the answer piece by piece |
| `stream_options` | object | `{"include_usage": true}` adds a last piece with the token counts |
| `max_tokens` | number | Longest answer, thinking included. Without it: until the model is done or the context is full |
| `temperature`, `top_p`, `top_k`, `min_p` | number | How freely it writes. Without them the engine's defaults apply |
| `frequency_penalty`, `presence_penalty`, `repeat_penalty` | number | Against repetition |
| `seed` | number | For answers you can repeat |
| `stop` | text or list | End the answer at these texts |
| `tools`, `tool_choice` | list, text | [Tool calls](#tool-calls) |
| `response_format` | object | [JSON output](#json-output) |
| `logprobs`, `top_logprobs` | true / false, number | Probabilities of each token |
| `chat_template_kwargs` | object | `{"enable_thinking": false}` turns thinking off, for models that can switch |
| `thinking_budget_tokens` | number | Longest thinking for this request (otherwise 8192 tokens) |

`n` must be 1.

The answer:

```json
{
  "id": "chatcmpl-vp29W5Ae0GQT5RddIMnNdXI2CJ4Kx541",
  "object": "chat.completion",
  "created": 1798143683,
  "model": "Qwen3-8B-Q4_K_M.gguf",
  "choices": [
    {"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": "Hello, lovely to meet you!"}}
  ],
  "usage": {"prompt_tokens": 14, "completion_tokens": 8, "total_tokens": 22, "prompt_tokens_details": {"cached_tokens": 0}},
  "timings": {"prompt_per_second": 378.5, "predicted_per_second": 187.5}
}
```

- `finish_reason` is `stop` (done), `length` (cut off by `max_tokens` or a full context) or `tool_calls`.
- Models that think return it separately, in `message.reasoning_content` (`delta.reasoning_content` when streaming).
- `timings` is an extra of llama.cpp (shortened here): how fast it read and wrote.

### Streaming

```python
stream = client.chat.completions.create(
    model="any",
    messages=[{"role": "user", "content": "Write two lines about the sea."}],
    stream=True,
)
for chunk in stream:
    if chunk.choices and chunk.choices[0].delta.content:
        print(chunk.choices[0].delta.content, end="", flush=True)
```

On the wire these are server-sent events, one JSON object per `data:` line, ending with `data: [DONE]`:

```
data: {"object":"chat.completion.chunk","choices":[{"index":0,"finish_reason":null,"delta":{"content":"Hel"}}], …}

data: {"object":"chat.completion.chunk","choices":[{"index":0,"finish_reason":"stop","delta":{}}], …}

data: [DONE]
```

Closing the connection stops the model.

In JavaScript (Node 18 or newer, no packages):

```js
const res = await fetch("http://127.0.0.1:1235/v1/chat/completions", {
  method: "POST",
  headers: { "Content-Type": "application/json", Authorization: "Bearer YOUR_KEY" },
  body: JSON.stringify({ stream: true, messages: [{ role: "user", content: "Write two lines about the sea." }] }),
});
if (!res.ok) throw new Error((await res.json()).error.message);

let rest = "";
const decoder = new TextDecoder();
for await (const part of res.body) {
  const lines = (rest + decoder.decode(part, { stream: true })).split("\n");
  rest = lines.pop();
  for (const line of lines) {
    if (!line.startsWith("data: ") || line.includes("[DONE]")) continue;
    const event = JSON.parse(line.slice(6));
    if (event.error) throw new Error(event.error.message);
    process.stdout.write(event.choices[0]?.delta?.content ?? "");
  }
}
```

### Pictures in messages

Needs a model that can see (marked on Lumen's Models page). Send the picture as a `data:` URL:

```python
import base64

picture = base64.b64encode(open("photo.jpg", "rb").read()).decode()
answer = client.chat.completions.create(
    model="any",
    messages=[{"role": "user", "content": [
        {"type": "text", "text": "What is in this picture?"},
        {"type": "image_url", "image_url": {"url": f"data:image/jpeg;base64,{picture}"}},
    ]}],
)
print(answer.choices[0].message.content)
```

A model that can't see answers with error `500`, "image input is not supported".

### Tool calls

You describe functions, the model asks for one, **your program** runs it and sends the result back. Lumen's own tools are
not involved. How well it works depends on the model.

```python
import json

tools = [{"type": "function", "function": {
    "name": "get_weather",
    "description": "The weather in a city right now",
    "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]},
}}]
messages = [{"role": "user", "content": "What's the weather in Paris?"}]

reply = client.chat.completions.create(model="any", messages=messages, tools=tools).choices[0].message
if reply.tool_calls:
    messages.append(reply)
    for call in reply.tool_calls:
        city = json.loads(call.function.arguments)["city"]
        messages.append({"role": "tool", "tool_call_id": call.id, "content": f"18 degrees and sunny in {city}"})
    reply = client.chat.completions.create(model="any", messages=messages, tools=tools).choices[0].message
print(reply.content)
```

Always check whether `tool_calls` is there: even with `"tool_choice": "required"` a small model may answer with text.

### JSON output

With a schema the engine only lets the model write JSON that fits it:

```python
answer = client.chat.completions.create(
    model="any",
    messages=[{"role": "user", "content": "Paris is the capital of France. Extract the facts."}],
    response_format={"type": "json_schema", "json_schema": {"name": "fact", "schema": {
        "type": "object",
        "properties": {"city": {"type": "string"}, "country": {"type": "string"}},
        "required": ["city", "country"],
    }}},
    max_tokens=2000,
)
print(answer.choices[0].message.content)
```

If `finish_reason` is `length`, the JSON was cut off: raise `max_tokens`.

## Responses

`POST /v1/responses` is OpenAI's newer interface, for programs that use it.

```python
response = client.responses.create(
    model="any",
    instructions="Answer briefly.",
    input="Why is the sky blue?",
    max_output_tokens=2000,
)
print(response.output_text)
```

- `input` is a text or a list of messages. `instructions` is the system prompt.
- `"stream": true` sends events such as `response.created`, `response.output_text.delta` and `response.completed`.
- An answer cut off by `max_output_tokens` has the status `incomplete`.
- **Nothing is stored.** `previous_response_id` gets a `400`: send the whole conversation in `input` each time. There is no
  `GET /v1/responses/{id}`, and OpenAI's hosted tools (web search, file search, code) don't exist here.

## Text completions

`POST /v1/completions` continues a text, without a conversation. `prompt` is required; the sampling fields are those of
chat completions.

```sh
curl http://127.0.0.1:1235/v1/completions \
  -H "Authorization: Bearer YOUR_KEY" -H "Content-Type: application/json" \
  -d '{"prompt": "Once upon a time", "max_tokens": 40}'
```

The text is in `choices[0].text`.

## Embeddings

`POST /v1/embeddings` turns texts into vectors, for search and comparison.

```python
result = client.embeddings.create(model="any", input=["a red fox", "a fire engine"], encoding_format="float")
print(len(result.data), len(result.data[0].embedding))  # 2 1024
```

- `input` is a text or a list of texts, each at most **2048 tokens**. A longer one gets a `400`: split it first.
- It always uses **Qwen3-Embedding 0.6B**, whatever `model` says: the model of Lumen's project search. It runs on the
  processor, beside the chat model, so it never causes a switch. The first use downloads it (about 640 MB).
- Vectors have **1024** numbers and length 1, so the dot product is the cosine similarity. `dimensions` is ignored.
- For search, this model does better when the *question* (not the documents) starts with an instruction, for example:
  `Instruct: Given a question, retrieve relevant passages\nQuery: how do I reset it?`

## Images

`POST /v1/images/generations` paints with the image model, add-ons and quality chosen in **Settings → Images**. The first
use downloads what is missing (several GB).

```python
import base64

result = client.images.generate(
    prompt="a red fox in the snow, forest, morning light",
    size="1536x1024",
    extra_body={"negative_prompt": "text, watermark", "seed": 42},
)
open("fox.png", "wb").write(base64.b64decode(result.data[0].b64_json))
```

| Field | Default | Meaning |
|---|---|---|
| `prompt` | **required** | What to paint |
| `n` | 1 | How many, up to 10; each with its own seed |
| `size` | square | `"<width>x<height>"`. Only the shape counts, see below |
| `negative_prompt` | empty | What to keep out (Lumen's addition; the usual ones are added anyway) |
| `seed` | random | Repeat or vary a picture (Lumen's addition) |
| `response_format` | `b64_json` | `url` returns `data:` URLs instead |

`model`, `quality` and `style` are ignored. The shape of `size` picks one of five formats:

| Width ÷ height | Format | Size at Standard quality |
|---|---|---|
| over 1.6 | wide | 1344×768 |
| 1.1 to 1.6 | landscape | 1216×832 |
| 0.9 to 1.1 | square | 1024×1024 |
| 0.625 to 0.9 | portrait | 832×1216 |
| under 0.625 | tall | 768×1344 |

*Fast* is smaller, *High* is 1.5 times and *Ultra* 2 times as wide and high.

```json
{
  "created": 1798132757,
  "model": "<the image model's name>",
  "data": [{"b64_json": "iVBORw0KGgo…", "seed": 42, "revised_prompt": "<the prompt that was painted>"}]
}
```

- The answer comes when all pictures are done, without signs of progress: set a long timeout.
- `409` while a reply or another picture is running. Closing the connection stops the painting.
- When the graphics memory is too small for both, the chat model steps aside and comes back afterwards.
- `400` for prompts that Lumen refuses: sexual content involving minors.
- Lumen keeps no copy of these pictures.

## Anthropic messages

`POST /v1/messages` is for programs written for Anthropic's API. The key goes in `x-api-key`, as those programs do it.

```sh
curl http://127.0.0.1:1235/v1/messages \
  -H "x-api-key: YOUR_KEY" -H "Content-Type: application/json" \
  -d '{"model": "any", "max_tokens": 200, "messages": [{"role": "user", "content": "Say hello."}]}'
```

```json
{
  "id": "chatcmpl-YWA2P7LJZtQTK7gsXk56XXPaaySR3nXv", "type": "message", "role": "assistant",
  "content": [{"type": "text", "text": "Hello!"}],
  "stop_reason": "end_turn", "stop_sequence": null,
  "usage": {"cache_read_input_tokens": 0, "input_tokens": 11, "output_tokens": 3}
}
```

`POST /v1/messages/count_tokens` takes the same body and answers `{"input_tokens": 11}`. It loads the model too.
Programs that add `/v1` themselves need the address without it: `http://127.0.0.1:1235`.

## Health

`GET /health` answers `{"status": "ok", "server": "Lumen"}` whenever the API is on, whether or not a model is loaded. It
needs the key like everything else, which makes it a quick test of address and key.

## Errors

Errors have OpenAI's shape. Those from llama.cpp also carry a `code`:

```json
{"error": {"message": "wrong API key: use the one in Lumen, Settings, Phone & API", "type": "authentication_error"}}
```

| Status | Why | What to do |
|---|---|---|
| `400` | The body isn't a JSON object, a field is missing or wrong, the text is longer than the context, or a refused image prompt | Read `message`. With `exceed_context_size_error`, shorten the text or raise the context size on Lumen's Engine page |
| `401` | Key missing or wrong | Copy it again from Settings |
| `403` | `/lumen/…`, or a request that looks like it comes from a website, while no key is set | Set a key |
| `404` | Unknown address, or unknown model in `/v1/models/{id}` | Check the path; see [the list](#all-endpoints) |
| `405` | `GET` instead of `POST`, or the other way round | |
| `409` | Another model is answering, or a picture can't be made during a reply | Try again when it is done |
| `413`, `431` | Body or headers too large | See [Limits](#limits) |
| `500` | The engine failed, or the model can't see pictures | Read `message` |
| `503` | No model is installed, or it could not be loaded | Look at Lumen's window |

**In a stream**, an error can come after the status `200` was sent, for example when loading fails. It then arrives as an
event: `data: {"error": {"message": …}}`, without a `[DONE]`.

## Limits

- One chat model at a time, one request at a time per model.
- Request bodies up to 64 MiB, headers up to 64 KiB.
- One request per connection (HTTP/1.1, `Connection: close`). There is no rate limit.
- No CORS headers: web pages from other sites can't read the answers in a browser. Call the API from a program or a server.
- Without a key, requests that could come from a website get `403`: those sent to a public name instead of `127.0.0.1`,
  `localhost`, `host.docker.internal` or a local name, and those a browser page sends that aren't `application/json`. Set a key to allow them.

## What is not supported

Audio (speech and transcription), image edits and variations, files, batches, fine-tuning, assistants and threads,
moderations, the Realtime API, and stored responses. They answer `404`.

## The web page's own endpoints

Lumen's page for phones and other computers uses `/lumen/…` to work with your **chats**. You can use it too, for a chat
that also appears in Lumen's window. It isn't part of the OpenAI protocol and may change between versions. It
**always** needs a key: without one in Settings, everything is `403`.

File contents, tool results and the thinking text are never sent. A command that waits for your OK is shown and can be [answered](#commands-that-wait-for-your-ok).

| Method | Path | Body | Answer |
|---|---|---|---|
| `GET` | `/lumen/state` | | `model`, `status` (a sentence), `led` (`ready`, `busy`, `idle`, `error`), `thinking` (the default), `vision`, `chats`, `models`, `projects`, `version` |
| `POST` | `/lumen/model` | `{"file"}` | Starts loading this installed model. `409` while a reply is running |
| `POST` | `/lumen/search` | `{"text"}` | `{"ids": […]}`: chats whose messages contain it |
| `POST` | `/lumen/chats` | `{"project"?}` | `{"id"}` of a new chat, in this project if given |
| `GET` | `/lumen/chats/{id}` | | The chat, see below |
| `GET` | `/lumen/chats/{id}/live` | | A stream of changes, see below |
| `POST` | `/lumen/chats/{id}/send` | `{"text", "think"?, "web"?, "research"?, "files"?}` | Sends a message. It waits in line when a reply is running |
| `POST` | `/lumen/chats/{id}/again` | `{"message"?, "text"?, "think"?, "web"?}` | Asks a question again (`message`: its id, otherwise the last one), with a new `text` if given. **Deletes what came after it** |
| `POST` | `/lumen/chats/{id}/confirm` | `{"ask", "decision"}` | Answers a command that waits for your OK, see below |
| `POST` | `/lumen/chats/{id}/stop` | | Stops the reply |
| `POST` | `/lumen/chats/{id}/rename` | `{"title"}` | Up to 120 characters |
| `POST` | `/lumen/chats/{id}/pin` | `{"pinned"}` | |
| `POST` | `/lumen/chats/{id}/delete` | | **Deletes the chat** |
| `GET` | `/lumen/images/{file}` | | A picture from a chat, by the `file` name in its messages |

Requests that only do something answer `{"ok": true}`. A chat that is gone answers `404`.

**`files`** is a list of up to 10 `{"name": "notes.txt", "data": "data:text/plain;base64,…"}`. A path on the computer is not accepted.

**A chat** has `id`, `title`, `pinned`, `project`, `busy`, `queued` (texts waiting in line), `used` and `room` (tokens of
the context), `ask` (a command that waits for your OK, or `null`) and `items`. Each item has a kind, `k`:

| `k` | Holds |
|---|---|
| `user` | `id`, `text`, `images`, `files` |
| `text` | `id`, `text`: what the model wrote |
| `work` | `tools` (names of the tools used), `secs` (time spent thinking) |
| `images` | `id`, `model`, `images` with `file`, `name`, `width`, `height`, `seed`, `prompt`, `negative` |
| `research` | `state`, `progress`, `step`, `sources` (how many) |
| `note`, `error` | `text`; an `error` with `unsent: true` is a message that was not stored: send it again |

**The live stream** sends one JSON object per line (`application/x-ndjson`), with empty lines in between to keep the connection open:

```
{"rev":"5-0-true","busy":true,"asks":false,"thinking":false,"reply":"3282…","start":true}
{"rev":"5-0-true","busy":true,"asks":false,"thinking":false,"reply":"3282…","add":"Hello, "}
```

| Field | Meaning |
|---|---|
| `rev` | Changed: something was stored, get the chat again |
| `busy` | A reply is running |
| `asks`, `ask` | A command waits for your OK, and which one (see below) |
| `loading` | The model is loading |
| `thinking`, `tool` | What the reply is doing; `tool` has `name`, `label` and `frac` (0 to 1) |
| `reply`, `start`, `add` | The reply being written: its id, that it starts from the beginning, and the next piece of text |

The stream ends when the key changes or the API is turned off.

### Commands that wait for your OK

In a project, the model asks before it runs a command, git or a tool of an MCP server. The reply waits until someone answers, in
Lumen's window or here. In `/lumen/state`, `asks` is `true` for a chat that waits; the chat itself and its live stream have `ask`:

```json
{"id": "d0b4…", "text": "The model wants to run a command", "command": "npm test", "folder": "shop"}
```

Answer with its `id` and a decision:

```bash
curl http://127.0.0.1:1235/lumen/chats/CHAT_ID/confirm -H "Authorization: Bearer YOUR_KEY" \
  -H "Content-Type: application/json" -d '{"ask": "d0b4…", "decision": "allow"}'
```

| `decision` | Does |
|---|---|
| `allow` | Runs it this once |
| `always` | Runs it, and everything of its kind (commands, git, or that MCP server) in this chat until Lumen closes |
| `deny` | Doesn't run it; the model goes on without it |

`409` means the question is no longer waiting: it was answered already, or the reply was stopped. **Read the command before you
allow it**: it runs on the computer with your rights.

```python
import json, urllib.request

def lumen(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request("http://127.0.0.1:1235/lumen/" + path, data, {"Authorization": "Bearer YOUR_KEY"})
    return urllib.request.urlopen(request)

chat = json.load(lumen("chats", {}))["id"]
lumen(f"chats/{chat}/send", {"text": "Say hello in five words.", "think": False})
started = False
for line in lumen(f"chats/{chat}/live"):
    if not line.strip():
        continue
    event = json.loads(line)
    print(event.get("add", ""), end="", flush=True)
    started = started or event["busy"]
    if started and not event["busy"]:
        break
```

## Troubleshooting

First look at **Last request** in Settings → Phone & API. Every request is also a line in `LumenData/logs/lumen.log`:

```
[api] 127.0.0.1 POST /v1/chat/completions -> 200
```

| What you see | Cause |
|---|---|
| No last request at all | The app never reached Lumen: wrong address, API off, another Wi-Fi (guest networks often separate devices), or the firewall |
| `401` | The key is missing or wrong in the app |
| `404` | The app calls something Lumen doesn't have, or adds the wrong path. Try the address with and without `/v1` |
| `409` | The app wants another model while one is answering |
| `499` | The app hung up before the answer, often because the model was still loading. Load the model in Lumen first, or raise the app's timeout |
| "no encrypted connection" in the log | The app refused Lumen's certificate: use the `http://` address |
| The app shows no models | Test address and key with `/v1/models` from the same device |
| "port … can't be used" in Settings | Another program has the port: choose another one |
| The first answer takes very long | The model is loading. *Idle unload* also makes this happen after a break |

## Security

- Off by default. When on, only this computer can connect until you allow other devices, which needs a key.
- Use a long, random key. Whoever has it can use your models and, through `/lumen/`, **read, write and delete your chats** and
  **allow commands** the model wants to run in a project.
- With `http://`, others on the same network could read the key and the messages. Use it at home, not on public Wi-Fi, or
  go through a private network such as Tailscale, which encrypts it.
- Never open the port to the internet.
- Programs can't change Lumen's settings or name a file on your computer. In a chat inside a project, a
  message sent through `/lumen/` can still make the model read and change that project's files, as in the window.
