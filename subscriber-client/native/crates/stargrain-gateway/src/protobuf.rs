//! A minimal decoder for OTLP logs in protobuf (`ExportLogsServiceRequest`), the encoding Claude
//! Code uses by default. It reads only what the receiver needs (resource and scope structure, each
//! log record's event name, body and attributes) and turns it into the same shape as OTLP JSON, so
//! [`crate::otlp::usage_from_logs`] handles both encodings. Unknown fields are skipped, as protobuf
//! requires. Tested against payloads made by the official OpenTelemetry protobuf bindings
//! (`tests/data/make_otlp_fixture.py`).

use serde_json::{json, Map, Value};

/// Nesting deeper than this is refused (OTLP attribute values can nest arrays and maps).
const MAX_DEPTH: u32 = 32;

#[derive(Debug, PartialEq, Eq)]
pub struct DecodeError(pub &'static str);

type Result<T> = std::result::Result<T, DecodeError>;

/// One field of a protobuf message.
enum Field<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32,
}

struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    fn varint(&mut self) -> Result<u64> {
        let mut out = 0u64;
        for shift in (0..64).step_by(7) {
            let (&b, rest) = self
                .buf
                .split_first()
                .ok_or(DecodeError("truncated varint"))?;
            self.buf = rest;
            out |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(DecodeError("varint too long"))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.buf.len() {
            return Err(DecodeError("truncated field"));
        }
        let (head, rest) = self.buf.split_at(n);
        self.buf = rest;
        Ok(head)
    }

    /// The next (field number, value), or `None` at the end of the message.
    fn next(&mut self) -> Result<Option<(u64, Field<'a>)>> {
        if self.buf.is_empty() {
            return Ok(None);
        }
        let key = self.varint()?;
        let field = match key & 7 {
            0 => Field::Varint(self.varint()?),
            1 => Field::Fixed64(u64::from_le_bytes(
                self.take(8)?.try_into().expect("8 bytes"),
            )),
            2 => {
                let len =
                    usize::try_from(self.varint()?).map_err(|_| DecodeError("length too large"))?;
                Field::Bytes(self.take(len)?)
            }
            5 => {
                self.take(4)?;
                Field::Fixed32
            }
            _ => return Err(DecodeError("unsupported wire type")),
        };
        Ok(Some((key >> 3, field)))
    }
}

fn fields(buf: &[u8]) -> Reader<'_> {
    Reader { buf }
}

fn utf8(b: &[u8]) -> Result<String> {
    std::str::from_utf8(b)
        .map(str::to_owned)
        .map_err(|_| DecodeError("invalid UTF-8"))
}

/// `AnyValue` as OTLP JSON: `{"stringValue": ...}`, `{"intValue": ...}` and so on.
fn any_value(buf: &[u8], depth: u32) -> Result<Value> {
    if depth > MAX_DEPTH {
        return Err(DecodeError("nested too deeply"));
    }
    let mut r = fields(buf);
    let mut out = json!({});
    while let Some((n, f)) = r.next()? {
        out = match (n, f) {
            (1, Field::Bytes(b)) => json!({"stringValue": utf8(b)?}),
            (2, Field::Varint(v)) => json!({"boolValue": v != 0}),
            (3, Field::Varint(v)) => json!({"intValue": v as i64}),
            (4, Field::Fixed64(v)) => json!({"doubleValue": f64::from_bits(v)}),
            (5, Field::Bytes(b)) => {
                let mut values = Vec::new();
                let mut a = fields(b);
                while let Some((n, f)) = a.next()? {
                    if let (1, Field::Bytes(v)) = (n, f) {
                        values.push(any_value(v, depth + 1)?);
                    }
                }
                json!({"arrayValue": {"values": values}})
            }
            (6, Field::Bytes(b)) => {
                let mut values = Vec::new();
                let mut m = fields(b);
                while let Some((n, f)) = m.next()? {
                    if let (1, Field::Bytes(kv)) = (n, f) {
                        values.push(key_value(kv, depth + 1)?);
                    }
                }
                json!({"kvlistValue": {"values": values}})
            }
            _ => out, // bytes values and unknown fields: not needed
        };
    }
    Ok(out)
}

fn key_value(buf: &[u8], depth: u32) -> Result<Value> {
    let mut r = fields(buf);
    let (mut key, mut value) = (String::new(), json!({}));
    while let Some((n, f)) = r.next()? {
        match (n, f) {
            (1, Field::Bytes(b)) => key = utf8(b)?,
            (2, Field::Bytes(b)) => value = any_value(b, depth + 1)?,
            _ => {}
        }
    }
    Ok(json!({"key": key, "value": value}))
}

fn attributes_in(buf: &[u8], field: u64) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    let mut r = fields(buf);
    while let Some((n, f)) = r.next()? {
        if let (true, Field::Bytes(b)) = (n == field, f) {
            out.push(key_value(b, 0)?);
        }
    }
    Ok(out)
}

fn log_record(buf: &[u8]) -> Result<Value> {
    let mut rec = Map::new();
    let mut attributes = Vec::new();
    let mut r = fields(buf);
    while let Some((n, f)) = r.next()? {
        match (n, f) {
            (5, Field::Bytes(b)) => {
                rec.insert("body".into(), any_value(b, 0)?);
            }
            (6, Field::Bytes(b)) => attributes.push(key_value(b, 0)?),
            (12, Field::Bytes(b)) => {
                rec.insert("eventName".into(), json!(utf8(b)?));
            }
            _ => {}
        }
    }
    rec.insert("attributes".into(), Value::Array(attributes));
    Ok(Value::Object(rec))
}

/// Decode an `ExportLogsServiceRequest` into OTLP JSON's shape.
pub fn logs_request_to_json(buf: &[u8]) -> Result<Value> {
    let mut resource_logs = Vec::new();
    let mut r = fields(buf);
    while let Some((n, f)) = r.next()? {
        let (1, Field::Bytes(rl)) = (n, f) else {
            continue;
        };
        let mut resource = json!({"attributes": []});
        let mut scope_logs = Vec::new();
        let mut rr = fields(rl);
        while let Some((n, f)) = rr.next()? {
            match (n, f) {
                (1, Field::Bytes(b)) => resource = json!({"attributes": attributes_in(b, 1)?}),
                (2, Field::Bytes(sl)) => {
                    let mut records = Vec::new();
                    let mut sr = fields(sl);
                    while let Some((n, f)) = sr.next()? {
                        if let (2, Field::Bytes(lr)) = (n, f) {
                            records.push(log_record(lr)?);
                        }
                    }
                    scope_logs.push(json!({"logRecords": records}));
                }
                _ => {}
            }
        }
        resource_logs.push(json!({"resource": resource, "scopeLogs": scope_logs}));
    }
    Ok(json!({"resourceLogs": resource_logs}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_input_is_an_error_not_a_panic() {
        assert!(
            logs_request_to_json(&[0x0a, 0x05, 0x01]).is_err(),
            "length beyond the buffer"
        );
        assert!(logs_request_to_json(&[0xff; 12]).is_err(), "endless varint");
        assert!(logs_request_to_json(&[0x0b]).is_err(), "group wire type");
        assert_eq!(
            logs_request_to_json(&[]).unwrap(),
            json!({"resourceLogs": []})
        );
        // 100 levels of nested arrays are refused rather than recursed into without bound.
        fn len_delimited(field: u8, inner: &[u8]) -> Vec<u8> {
            let mut out = vec![(field << 3) | 2];
            let mut n = inner.len();
            loop {
                let byte = (n & 0x7f) as u8;
                n >>= 7;
                if n == 0 {
                    out.push(byte);
                    break;
                }
                out.push(byte | 0x80);
            }
            out.extend_from_slice(inner);
            out
        }
        let mut v = len_delimited(1, b"x"); // AnyValue { string_value: "x" }
        for _ in 0..100 {
            // AnyValue { array_value: ArrayValue { values: [v] } }
            v = len_delimited(5, &len_delimited(1, &v));
        }
        assert_eq!(any_value(&v, 0), Err(DecodeError("nested too deeply")));
        let shallow = len_delimited(5, &len_delimited(1, &len_delimited(1, b"x")));
        assert_eq!(
            any_value(&shallow, 0).unwrap(),
            json!({"arrayValue": {"values": [{"stringValue": "x"}]}})
        );
    }
}
