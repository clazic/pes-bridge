//! 프로세스 묶음 끝내기 — AI · 조사 CLI 를 새 프로세스 묶음(유닉스 process group)으로 띄우고, 끝낼 때 묶음째 끝낸다
//! (AI 가 띄운 셸 · 도구 프로세스가 남아 출력 줄을 붙잡지 않게). unsafe 없이: 유닉스는 nix 의 killpg, Windows 는 taskkill /T.

/// 띄우기 전에 부른다 — 유닉스: 새 프로세스 묶음(묶음 번호 = 그 프로세스 번호)
pub fn own_group(cmd: &mut tokio::process::Command) {
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        let _ = cmd;
    }
}

/// 묶음 전체를 끝낸다. 실패하면 까닭을 돌려준다(부른 쪽이 로그에 남긴다)
pub fn kill_tree(pid: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use nix::sys::signal::{Signal, killpg};
        use nix::unistd::Pid;
        let p = i32::try_from(pid).map_err(|_| format!("프로세스 번호가 맞지 않아요: {pid}"))?;
        killpg(Pid::from_raw(p), Signal::SIGKILL)
            .map_err(|e| format!("프로세스 묶음 {pid} 을 끝내지 못했어요: {e}"))
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output()
            .map_err(|e| format!("taskkill 을 돌리지 못했어요: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "taskkill 이 실패했어요: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }
}

/// 띄운 프로세스와 그 묶음 — 띄운 바로 뒤 attach, 끝낼 때 kill.
/// 유닉스: 프로세스 묶음(own_group)째 SIGKILL.
/// Windows: taskkill /T 는 부모를 따라 내려가므로, 가운데 프로세스(셸)가 먼저 끝나 부모가 없어진 손자를 놓친다(win-d-0001 진단).
/// 그래서 띄운 바로 뒤 작업 묶음(Job Object)에 넣는다 — 손자는 묶음을 이어받고, 끝낼 때 묶음 안 프로세스를 모두 끝낸다.
/// 묶음은 「닫힐 때 끝내기」를 켜지 않는다(정상으로 끝난 뒤 남겨 둔 브라우저 같은 것을 닫지 않게 — 유닉스와 같게).
/// 남는 틈: 띄운 뒤 묶음에 넣기까지(마이크로초) 그 프로세스가 띄운 자식은 묶음 밖이다 — 그 자식도 taskkill /T 로 끝낸다
pub struct Group {
    pid: Option<u32>,
    #[cfg(windows)]
    job: Option<win32job::Job>,
}

impl Group {
    pub fn attach(child: &tokio::process::Child) -> Self {
        #[cfg(windows)]
        {
            let job = child.raw_handle().and_then(|h| {
                let job = match win32job::Job::create() {
                    Ok(j) => j,
                    Err(e) => {
                        crate::log::line(&format!(
                            "작업 묶음을 만들지 못했어요(taskkill /T 로만 끝내요): {e}"
                        ));
                        return None;
                    }
                };
                match job.assign_process(h as isize) {
                    Ok(()) => Some(job),
                    Err(e) => {
                        crate::log::line(&format!(
                            "작업 묶음에 넣지 못했어요(taskkill /T 로만 끝내요): {e}"
                        ));
                        None
                    }
                }
            });
            Self {
                pid: child.id(),
                job,
            }
        }
        #[cfg(not(windows))]
        {
            Self { pid: child.id() }
        }
    }

    /// 묶음 전체를 끝낸다. 실패하면 까닭을 돌려준다(부른 쪽이 로그에 남긴다)
    pub fn kill(&self) -> Result<(), String> {
        #[cfg(windows)]
        {
            let mut ids: Vec<String> = Vec::new();
            if let Some(j) = &self.job {
                match j.query_process_id_list() {
                    Ok(v) => ids.extend(v.iter().map(|p| p.to_string())),
                    Err(e) => {
                        crate::log::line(&format!("작업 묶음의 프로세스 목록을 읽지 못했어요: {e}"))
                    }
                }
            }
            // 뿌리부터 부모를 따라 — 묶음에 넣기 전에 뜬 자식까지
            let tree = self.pid.map(kill_tree);
            let root = self.pid.map(|r| r.to_string());
            let rest: Vec<String> = ids
                .into_iter()
                .filter(|p| Some(p.as_str()) != root.as_deref())
                .collect();
            let left = if rest.is_empty() {
                Ok(())
            } else {
                let mut a: Vec<&str> = Vec::new();
                for p in &rest {
                    a.push("/PID");
                    a.push(p);
                }
                a.push("/F");
                std::process::Command::new("taskkill")
                    .args(&a)
                    .output()
                    .map_err(|e| format!("taskkill 을 돌리지 못했어요: {e}"))
                    .map(|_| ())
            };
            match (tree, left) {
                (Some(Err(e)), _) if self.job.is_none() => Err(e),
                (None, _) if self.job.is_none() => {
                    Err("프로세스 번호를 몰라 묶음째 끝내지 못했어요".to_string())
                }
                (_, Err(e)) => Err(e),
                _ => Ok(()),
            }
        }
        #[cfg(not(windows))]
        {
            match self.pid {
                Some(p) => kill_tree(p),
                None => Err("프로세스 번호를 몰라 묶음째 끝내지 못했어요".to_string()),
            }
        }
    }
}

/// 시험 도우미 — 셸 없이 Node 로(맥 · Windows 같은 시험). AI 처럼 손자 프로세스를 띄워 출력 줄을 붙잡게 한다
#[cfg(test)]
pub mod testing {
    use std::path::{Path, PathBuf};

    /// 시험이 쓰는 node(가짜 AI 도 Node). 없으면 시험이 실패로 알린다
    pub fn node() -> Result<PathBuf, String> {
        crate::paths::which("node")
            .ok_or_else(|| "시험에 node 가 필요해요(PATH 에 없음)".to_string())
    }

    /// node 인자 — 말없이 5분 자는 프로세스. 출력 줄을 물려받은 손자(5분 잠)를 띄워 그 번호를 pidf 에 쓴다
    pub fn tree_args(pidf: &Path) -> Vec<String> {
        let js = "const {spawn}=require('child_process');const fs=require('fs');\
                  const c=spawn(process.execPath,['-e','setTimeout(()=>{},300000)'],{stdio:'inherit'});\
                  fs.writeFileSync(process.argv[1],String(c.pid));setTimeout(()=>{},300000)";
        vec!["-e".to_string(), js.to_string(), pidf.display().to_string()]
    }

    /// 그 프로세스가 아직 살아 있는지(node 의 process.kill(pid, 0) — 맥 · Windows 같음)
    pub fn alive(node: &Path, pid: &str) -> Result<bool, std::io::Error> {
        let js =
            "try{process.kill(Number(process.argv[1]),0);process.exit(0)}catch(e){process.exit(1)}";
        Ok(std::process::Command::new(node)
            .args(["-e", js, pid])
            .status()?
            .success())
    }

    /// 손자 번호 파일이 생길 때까지(띄우기가 느린 Windows) 기다려 읽는다
    pub fn read_pid(pidf: &Path) -> Result<String, std::io::Error> {
        for _ in 0..50 {
            if let Ok(s) = std::fs::read_to_string(pidf)
                && !s.trim().is_empty()
            {
                return Ok(s.trim().to_string());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        std::fs::read_to_string(pidf).map(|s| s.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{alive, node, read_pid};

    /// 가운데 셸이 뒤에 도는 도구를 남기고 먼저 끝난 때(손자의 부모가 없다) — 묶음째 끝내면 그 손자도 끝나야 한다.
    /// 뿌리는 Node 가 아닌 셸(유닉스 sh · Windows cmd) — Node 는 Windows 에서 자식을 스스로 작업 묶음에 넣어 이 경우를 가린다
    #[tokio::test]
    async fn kill_tree_reaches_orphaned_grandchildren() -> Result<(), Box<dyn std::error::Error>> {
        let d = tempfile::tempdir()?;
        let pidf = d.path().join("child.pid");
        let js = d.path().join("sleeper.js");
        std::fs::write(
            &js,
            "require('fs').writeFileSync(process.argv[2], String(process.pid)); setTimeout(() => {}, 300000)",
        )?;
        let node = node()?;
        #[cfg(unix)]
        let mut cmd = {
            let inner = format!(
                "'{}' '{}' '{}' &",
                node.display(),
                js.display(),
                pidf.display()
            );
            let mut c = tokio::process::Command::new("/bin/sh");
            c.args(["-c", &format!("/bin/sh -c \"{inner}\"; sleep 300")]);
            c
        };
        #[cfg(windows)]
        let mut cmd = {
            let mut c = tokio::process::Command::new("cmd.exe");
            c.raw_arg(format!(
                "/d /c \"cmd /d /c start \"\" /b \"{}\" \"{}\" \"{}\" & ping -n 300 127.0.0.1 >nul\"",
                node.display(),
                js.display(),
                pidf.display()
            ));
            c
        };
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        super::own_group(&mut cmd);
        let mut child = cmd.spawn()?;
        let grp = super::Group::attach(&child);
        let pid = read_pid(&pidf)?;
        assert!(alive(&node, &pid)?, "손자 {pid} 가 떠 있어야 해요");
        grp.kill()?;
        let _ = child.wait().await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(!alive(&node, &pid)?, "손자 프로세스 {pid} 가 살아 있어요");
        Ok(())
    }
}
