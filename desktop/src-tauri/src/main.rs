// Prevents additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|argument| argument == "join") {
        #[cfg(feature = "diagnostics-test")]
        {
            if args.as_slice() != ["join", "--ticket-stdin"] {
                eprintln!("unsupported test invocation");
                std::process::exit(2);
            }
            if std::env::var("BORU_TEST_DIAGNOSTICS_TOKEN")
                .map(|token| token.is_empty())
                .unwrap_or(true)
            {
                eprintln!("test diagnostics token is not configured");
                std::process::exit(2);
            }
            match read_stdin_invitation(std::io::stdin().lock()) {
                Ok(payload) => boru_desktop_lib::run_with_stdin_invitation(payload),
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(2);
                }
            }
            return;
        }
        #[cfg(not(feature = "diagnostics-test"))]
        {
            eprintln!("unsupported invocation");
            std::process::exit(2);
        }
    }
    boru_desktop_lib::run()
}

#[cfg(feature = "diagnostics-test")]
fn read_stdin_invitation(reader: impl std::io::Read) -> Result<String, &'static str> {
    use std::io::Read;

    const MAX_BYTES: usize = boru_core::invitation_ingress::MAX_INVITATION_FILE_LEN;
    let mut bytes = Vec::new();
    reader
        .take((MAX_BYTES as u64) + 2)
        .read_to_end(&mut bytes)
        .map_err(|_| "could not read invitation from stdin")?;
    if bytes.len() > MAX_BYTES + 1 {
        return Err("stdin invitation is too large");
    }
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    if bytes.len() > MAX_BYTES {
        return Err("stdin invitation is too large");
    }
    if bytes.is_empty() || bytes.contains(&b'\n') || bytes.contains(&b'\r') {
        return Err("stdin must contain one invitation line");
    }
    String::from_utf8(bytes).map_err(|_| "stdin invitation is not valid UTF-8")
}

#[cfg(all(test, feature = "diagnostics-test"))]
mod stdin_tests {
    use super::read_stdin_invitation;
    use std::io::Cursor;

    #[test]
    fn reads_one_ticket_line_without_normalizing_its_contents() {
        let payload = b"boru-managed2:exact-payload";
        let mut input = payload.to_vec();
        input.push(b'\n');
        assert_eq!(
            read_stdin_invitation(Cursor::new(input))
                .unwrap()
                .as_bytes(),
            payload
        );
    }

    #[test]
    fn rejects_empty_multiline_oversized_and_invalid_utf8_input() {
        let max_bytes = boru_core::invitation_ingress::MAX_INVITATION_FILE_LEN;
        assert!(read_stdin_invitation(Cursor::new(Vec::<u8>::new())).is_err());
        assert!(read_stdin_invitation(Cursor::new(b"a\nb\n".to_vec())).is_err());
        assert!(read_stdin_invitation(Cursor::new(vec![b'a'; max_bytes + 1])).is_err());
        assert!(read_stdin_invitation(Cursor::new(vec![0xff])).is_err());
    }

    #[test]
    fn accepts_maximum_payload_with_one_transport_newline() {
        let max_bytes = boru_core::invitation_ingress::MAX_INVITATION_FILE_LEN;
        let mut input = vec![b'a'; max_bytes];
        input.push(b'\n');
        assert_eq!(
            read_stdin_invitation(Cursor::new(input)).unwrap().len(),
            max_bytes
        );
    }
}
