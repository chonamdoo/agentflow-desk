use std::iter::Peekable;
use std::str::Chars;

fn word(input: &mut Peekable<Chars<'_>>) -> Option<String> {
    while input.next_if_eq(&' ').is_some() {}
    let mut value = String::new();
    let mut quote = None;
    let mut started = false;
    while let Some(&ch) = input.peek() {
        if quote.is_none() && matches!(ch, ' ' | '>') {
            break;
        }
        started = true;
        input.next();
        match (quote, ch) {
            (None, '\'' | '"') => quote = Some(ch),
            (Some(delimiter), c) if c == delimiter => quote = None,
            (Some('"'), '\\') if input.peek().is_some_and(|c| "ntr".contains(*c)) => value.push(ch),
            (Some('"'), '$' | '\x60' | '\\') => return None,
            (Some(_), _) => value.push(ch),
            (None, '\\') if input.next_if_eq(&'\'').is_some() => value.push('\''),
            (None, c) if c.is_alphanumeric() || "_./%:,=-+".contains(c) => value.push(ch),
            _ => return None,
        }
    }
    (started && quote.is_none()).then_some(value)
}

fn redirect(command: &str) -> Option<String> {
    let mut input = command.chars().peekable();
    if !matches!(word(&mut input)?.as_str(), "printf" | "echo") {
        return None;
    }
    loop {
        while input.next_if_eq(&' ').is_some() {}
        if input.next_if_eq(&'>').is_some() {
            input.next_if_eq(&'>');
            break;
        }
        let mut raw = input.clone();
        let numeric = raw.peek().is_some_and(char::is_ascii_digit);
        if numeric && raw.find(|c| !c.is_ascii_digit()) == Some('>') {
            return None;
        }
        word(&mut input)?;
    }
    let path = word(&mut input)?;
    if input.any(|c| c != ' ') {
        return None;
    }
    let path = path.trim_start_matches("./");
    if path
        .split('/')
        .any(|part| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git"))
        || !path
            .chars()
            .all(|c| c.is_alphanumeric() || "_./- ".contains(c))
    {
        return None;
    }
    Some(path.to_owned())
}

pub(super) fn output_path(command: &str) -> Option<String> {
    if command.len() > super::MAX_TURN_PATCH || command.chars().any(char::is_control) {
        return None;
    }
    let mut input = command.chars().peekable();
    let shell = word(&mut input)?;
    let executable = shell
        .strip_prefix("/bin/")
        .or_else(|| shell.strip_prefix("/usr/bin/"))
        .unwrap_or(&shell);
    if !matches!(executable, "sh" | "bash" | "zsh") {
        return redirect(command);
    }
    if !matches!(word(&mut input)?.as_str(), "-lc" | "-c") {
        return None;
    }
    let script = word(&mut input)?;
    if input.any(|c| c != ' ') {
        return None;
    }
    redirect(&script)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_a_single_literal_output_redirect() {
        for (command, expected) in [
            ("printf '%s\\n' hello > c882.txt", "c882.txt"),
            ("echo '123'>out.txt", "out.txt"),
            ("printf ''>out.txt", "out.txt"),
            (r#"sh -c "echo ok > out""#, "out"),
            ("echo foo > ././out", "out"),
            ("echo 123 >out.txt", "out.txt"),
            ("echo ok >> './src/새 파일.md'", "src/새 파일.md"),
            (r#"/bin/zsh -lc 'printf "%s\n" ok > out'"#, "out"),
            (r#"bash -c 'printf '\''%s'\'' ok > out'"#, "out"),
        ] {
            assert_eq!(output_path(command).as_deref(), Some(expected), "{command}");
        }
        let long = format!("echo {} > out", "a".repeat(super::super::MAX_TURN_PATCH));
        assert_eq!(output_path(&long), None);
        for command in [
            "echo 'a > fake.txt'",
            "echo ok # > fake.txt",
            "echo ok > ../outside",
            "echo ok > /dev/null",
            "echo ok > .git/config",
            "echo ok 2> error.txt",
            "echo ok > .GIT/config",
            "echo ok > sub/.Git/config",
            "echo ok > one > two",
            "printf x > $name",
            "printf x > file && true",
            "echo ok > file\ntrue",
            "echo ok > file | cat",
            "echo ok > 'unterminated",
            "sh -c 'echo ok > file' || true",
            "true || echo ok > file",
            "printf $(pwd) > file",
            r#"sh -c "echo $HOME > out""#,
            "cd subdir && echo hi > file",
        ] {
            assert_eq!(output_path(command), None, "{command}");
        }
    }
}
