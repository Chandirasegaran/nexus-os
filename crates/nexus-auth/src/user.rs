//! Who may sign in, from the account database.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub full_name: String,
    pub uid: u32,
    pub home: String,
}

fn parse(line: &str) -> Option<(User, &str)> {
    let mut f = line.split(':');
    let name = f.next()?;
    let uid = f.nth(1)?.parse().ok()?;
    let gecos = f.nth(1)?;
    let home = f.next()?;
    let shell = f.next()?;
    let full_name = gecos.split(',').next().unwrap_or_default();
    Some((
        User {
            name: name.into(),
            full_name: full_name.into(),
            uid,
            home: home.into(),
        },
        shell,
    ))
}

/// People: ordinary user ids with a shell that lets them in.
pub fn people(passwd: &str) -> Vec<User> {
    passwd
        .lines()
        .filter_map(parse)
        .filter(|(u, shell)| {
            (1000..60_000).contains(&u.uid)
                && !shell.ends_with("nologin")
                && !shell.ends_with("false")
        })
        .map(|(u, _)| u)
        .collect()
}

/// The user this process runs as.
pub fn current(passwd: &str) -> Option<User> {
    // SAFETY: getuid cannot fail.
    let uid = unsafe { libc::getuid() };
    passwd
        .lines()
        .filter_map(parse)
        .map(|(u, _)| u)
        .find(|u| u.uid == uid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_people_are_listed() {
        let text = "root:x:0:0:root:/root:/bin/zsh\n\
                    _greetd:x:109:115::/var/lib/greetd:/bin/false\n\
                    asha:x:1000:1000:Asha R,,,:/home/asha:/usr/bin/zsh\n\
                    svc:x:1001:1001::/srv:/usr/sbin/nologin\n\
                    nobody:x:65534:65534::/nonexistent:/usr/sbin/nologin\n";
        let p = people(text);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].name.as_str(), p[0].full_name.as_str()), ("asha", "Asha R"));
    }
}
