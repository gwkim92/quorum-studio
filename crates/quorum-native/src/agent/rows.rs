//! What a CLI prints, one JSON value in each row.
use crate::Result;
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

// Only a single row is limited: how much a long turn prints in total says
// nothing about it, and the host keeps little of it. One row can hold a whole
// document, because Claude prints a PDF that it opened twice in base64.
const ROW_BYTES: u64 = 64 * 1024 * 1024;

pub(super) async fn next(from: &mut (impl AsyncBufRead + Unpin)) -> Result<Value> {
    loop {
        let row = read(from, ROW_BYTES).await?;
        if !row.iter().all(u8::is_ascii_whitespace) {
            return serde_json::from_slice(&row).map_err(|_| "INVALID_RESPONSE");
        }
    }
}

async fn read(from: &mut (impl AsyncBufRead + Unpin), limit: u64) -> Result<Vec<u8>> {
    let mut row = Vec::new();
    match from.take(limit + 1).read_until(b'\n', &mut row).await {
        Ok(0) | Err(_) => Err("DISCONNECTED"),
        Ok(read) if read as u64 > limit => Err("OUTPUT_LIMIT"),
        Ok(_) => Ok(row),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::transport_tests::scripted_link;

    #[tokio::test]
    async fn only_the_size_of_a_single_row_is_limited() {
        let mut rows = &b"1234567\n12345678\n"[..];
        assert_eq!(read(&mut rows, 8).await.as_deref(), Ok(&b"1234567\n"[..]));
        assert_eq!(read(&mut rows, 8).await, Err("OUTPUT_LIMIT"));
        assert_eq!(read(&mut &b""[..], 8).await, Err("DISCONNECTED"));
    }

    // 40 tool results of 512 KiB, more than the 16 MiB that once ended a turn.
    #[tokio::test]
    async fn a_turn_with_a_lot_of_tool_output_still_gives_its_answer() {
        let script = r#"cat >/dev/null
text=$(head -c 524288 /dev/zero | tr '\0' x)
count=0
while [ $count -lt 40 ]; do
  printf '{"type":"user","message":{"content":[{"type":"tool_result","content":"%s"}]}}\n' "$text"
  count=$((count + 1))
done
echo '{"type":"result","result":"답변"}'"#;
        let (result, _, _) =
            scripted_link("claude", false, script, Default::default(), |_| {}).await;
        assert_eq!(result.as_deref(), Ok("답변"));
    }
}
