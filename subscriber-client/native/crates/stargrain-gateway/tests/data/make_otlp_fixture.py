"""Builds otlp-logs.pb and otlp-logs.json with the official OpenTelemetry protobuf bindings, so the
gateway's own protobuf decoder is tested against an independent encoder.

The records follow each tool's source code (checked 2026-12-01):
- Claude Code 2.1.333: `api_request` events built by its usage helper (model, input_tokens,
  output_tokens, cache_read_tokens, cache_creation_tokens, cost_usd).
- Gemini CLI (packages/core/src/telemetry/types.ts): `gemini_cli.api_response`.
- Codex CLI (codex-rs/otel/src/events/session_telemetry.rs): `codex.sse_event` with
  event.kind = response.completed; counts formatted with Display, so some arrive as strings.

Run: python make_otlp_fixture.py  (needs opentelemetry-proto)
"""
from pathlib import Path

from google.protobuf import json_format
from opentelemetry.proto.collector.logs.v1.logs_service_pb2 import ExportLogsServiceRequest
from opentelemetry.proto.common.v1.common_pb2 import AnyValue, KeyValue
from opentelemetry.proto.logs.v1.logs_pb2 import LogRecord


def kv(key, value):
    if isinstance(value, bool):
        v = AnyValue(bool_value=value)
    elif isinstance(value, int):
        v = AnyValue(int_value=value)
    elif isinstance(value, float):
        v = AnyValue(double_value=value)
    else:
        v = AnyValue(string_value=value)
    return KeyValue(key=key, value=v)


def record(body=None, event_name=None, **attrs):
    r = LogRecord(time_unix_nano=1_796_000_000_000_000_000, attributes=[kv(k.replace("__", "."), v) for k, v in attrs.items()])
    if body is not None:
        r.body.CopyFrom(AnyValue(string_value=body))
    if event_name is not None:
        r.event_name = event_name
    return r


req = ExportLogsServiceRequest()
rl = req.resource_logs.add()
rl.resource.attributes.append(kv("service.name", "claude-code"))
sl = rl.scope_logs.add()
sl.log_records.extend([
    record("claude_code.api_request", event__name="api_request", model="claude-sonnet-5-5", input_tokens=12,
           output_tokens=300, cache_read_tokens=1000, cache_creation_tokens=50, cost_usd=0.0123),
    record("claude_code.tool_result", event__name="tool_result", tool_name="Bash"),
    # Newer OTLP exporters put the event name in LogRecord.event_name (field 12) instead.
    record(event_name="claude_code.api_request", model="claude-opus-5-5", input_tokens=7, output_tokens=9),
])
rl = req.resource_logs.add()
rl.resource.attributes.append(kv("service.name", "gemini-cli"))
rl.scope_logs.add().log_records.extend([
    record("API response from gemini-3-pro. Status: 200. Duration: 900ms.", event__name="gemini_cli.api_response",
           model="gemini-3-pro", input_token_count=30, output_token_count=40, cached_content_token_count=10,
           thoughts_token_count=100, tool_token_count=5, total_token_count=175, status_code=200),
    record(event__name="gemini_cli.api_request", model="gemini-3-pro"),
])
rl = req.resource_logs.add()
rl.resource.attributes.append(kv("service.name", "codex_cli_rs"))
rl.scope_logs.add().log_records.extend([
    record(event__name="codex.sse_event", event__kind="response.completed", model="gpt-5.6-codex",
           input_token_count="500", output_token_count="120", cached_token_count=200, reasoning_token_count=60,
           user__email="someone@example.org"),
    record(event__name="codex.sse_event", event__kind="response.completed", model="gpt-5.6-codex",
           error__message="stream closed"),
    record(event__name="codex.sse_event", event__kind="response.output_text.delta", model="gpt-5.6-codex"),
])

here = Path(__file__).parent
(here / "otlp-logs.pb").write_bytes(req.SerializeToString())
(here / "otlp-logs.json").write_text(json_format.MessageToJson(req) + "\n")
print(len(req.SerializeToString()), "bytes")
