use super::*;

pub(in crate::sessions) enum Resume {
    Unique(ProcessIdentity, PathBuf),
    Ambiguous,
}

#[derive(Default)]
pub(in crate::sessions) struct Resumes(BTreeMap<String, Resume>);

impl Resumes {
    pub(in crate::sessions) fn scan(env: &Environment) -> Result<Self> {
        let mut resumes = Self::default();
        for (pid, exe) in tools::running_processes(env, Tool::Codex)? {
            if !process::codex_client(env, &exe) {
                continue;
            }
            let proc = PathBuf::from(format!("/proc/{}", pid.identifier));
            let Ok(bytes) = fs::read(proc.join("cmdline")) else {
                continue;
            };
            let Ok(argv) = std::str::from_utf8(&bytes) else {
                continue;
            };
            let args = argv.split_terminator('\0').skip(1).collect::<Vec<_>>();
            let ["resume", id, ..] = args.as_slice() else {
                continue;
            };
            // A second client requesting this ID makes attribution unsafe,
            // even if its flags or directory differ from the first client's.
            let candidate = match proc.join("cwd").read_link() {
                Ok(cwd)
                    if Preferences::parse(Tool::Codex, id, &args).is_some()
                        && evidence::terminal(&proc).unwrap_or(false)
                        && proc.join("exe").read_link().ok() == Some(exe)
                        && process::alive(&pid)? =>
                {
                    Resume::Unique(pid, cwd)
                }
                _ => Resume::Ambiguous,
            };
            resumes
                .0
                .entry((*id).to_owned())
                .and_modify(|entry| *entry = Resume::Ambiguous)
                .or_insert(candidate);
        }
        Ok(resumes)
    }

    pub(in crate::sessions) fn get(
        &self,
        env: &Environment,
        id: &str,
        cwd: &str,
    ) -> Option<&Resume> {
        self.0.get(id).filter(|candidate| match candidate {
            Resume::Unique(_, project) => *project == env.path(cwd),
            Resume::Ambiguous => true,
        })
    }
}
