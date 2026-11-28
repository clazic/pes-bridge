//! 이 컴퓨터 — 기기 ID(하드웨어 UUID 의 지문)와 계정 폴더의 기기 키(ECDSA P-256, device.json).
//! Node 브리지(worker.mjs deviceInfo · relay.mjs Vault)와 같은 꼴이라 같은 파일을 함께 쓴다.
//! 기기 키는 브리지가 PES 에 올리는 근거 기록 · 작업 로그에 서명한다 — 연결 토큰은 AI 프로세스도 갖고 있어서(MCP 연결)
//! 토큰만으로는 근거 기록을 올리지 못하게 하려는 것이다.
use crate::paths::write_private;
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

pub struct DeviceKey {
    key: SigningKey,
    /// 공개 키(압축 안 한 65바이트)의 base64 — PES 에 묶을 때 보낸다
    pub public: String,
}

impl DeviceKey {
    /// 계정 폴더의 device.json — 없으면 만든다(개인 키는 이 파일에만, 0600)
    pub fn load_or_create(dir: &Path) -> Result<Self> {
        let file = dir.join("device.json");
        if let Ok(raw) = std::fs::read_to_string(&file) {
            let j: Value = serde_json::from_str(&raw).context("device.json 이 JSON 이 아니에요")?;
            let d = j
                .pointer("/jwk/d")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("device.json 에 개인 키가 없어요"))?;
            let bytes = URL_SAFE_NO_PAD
                .decode(d)
                .context("device.json 개인 키를 읽지 못했어요")?;
            let key = SigningKey::from_slice(&bytes)
                .map_err(|e| anyhow!("device.json 개인 키가 맞지 않아요: {e}"))?;
            let public = STANDARD.encode(key.verifying_key().to_encoded_point(false).as_bytes());
            return Ok(Self { key, public });
        }
        let key = SigningKey::random(&mut rand::rngs::OsRng);
        let point = key.verifying_key().to_encoded_point(false);
        let raw = point.as_bytes();
        let (x, y) = (
            raw.get(1..33).unwrap_or_default(),
            raw.get(33..65).unwrap_or_default(),
        );
        let public = STANDARD.encode(raw);
        // WebCrypto exportKey('jwk') 꼴 — Node 브리지가 그대로 읽는다
        let j = json!({
            "jwk": { "kty": "EC", "crv": "P-256", "x": URL_SAFE_NO_PAD.encode(x), "y": URL_SAFE_NO_PAD.encode(y),
                     "d": URL_SAFE_NO_PAD.encode(key.to_bytes()), "ext": true, "key_ops": ["sign"] },
            "pub": public,
        });
        write_private(&file, serde_json::to_string(&j)?.as_bytes())?;
        Ok(Self { key, public })
    }

    /// 글에 서명 → base64(r‖s 64바이트, WebCrypto ECDSA 와 같은 꼴)
    pub fn sign(&self, msg: &str) -> String {
        let sig: Signature = self.key.sign(msg.as_bytes());
        STANDARD.encode(sig.to_bytes())
    }
}

/// Windows 에서 콘솔 창을 띄우지 않는 프로세스 만들기 표시(CREATE_NO_WINDOW)
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 도우미 명령 하나(5초 안) → 표준 출력. 못 부름 · 시간 넘김 · 실패 종료면 (까닭, 그때까지의 표준 출력)
async fn run1_result(cmd: &str, args: &[&str]) -> Result<String, (String, String)> {
    let mut c = tokio::process::Command::new(cmd);
    c.args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    // 상시 실행(작업 스케줄러)에서 reg · wmic · powershell 을 부를 때마다 검은 창이 번쩍이지 않게
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    let fut = c.output();
    match tokio::time::timeout(std::time::Duration::from_secs(5), fut).await {
        Ok(Ok(o)) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(Ok(o)) => Err((
            format!(
                "{cmd} 이 실패로 끝났어요({}) {}",
                o.status,
                String::from_utf8_lossy(&o.stderr).trim()
            ),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        )),
        Ok(Err(e)) => Err((format!("{cmd} 을 부르지 못했어요: {e}"), String::new())),
        Err(_) => Err((format!("{cmd} 이 5초 안에 끝나지 않았어요"), String::new())),
    }
}

/// 도우미 명령 하나 — 실패하면 까닭을 로그에 남기고 나온 만큼의 출력(못 불렀으면 빈 글 — 그 칸은 비워 보내고, 기기 ID 는 무작위 값으로)
async fn run1(cmd: &str, args: &[&str]) -> String {
    match run1_result(cmd, args).await {
        Ok(s) => s,
        Err((why, out)) => {
            crate::log::line(&format!("컴퓨터 정보를 읽지 못했어요 — {why}"));
            out
        }
    }
}

/// 기기 ID — 하드웨어 UUID 의 sha256 앞 32자(UUID 자체는 보내지 않는다). 못 읽으면 conf/machine-id 에 만든 무작위 값
pub async fn machine_id(conf: &Path) -> String {
    let mut hw = String::new();
    if cfg!(target_os = "macos") {
        let o = run1("/usr/sbin/ioreg", &["-rd1", "-c", "IOPlatformExpertDevice"]).await;
        if let Some(rest) = o.split("\"IOPlatformUUID\" = \"").nth(1) {
            hw = rest.split('"').next().unwrap_or_default().to_string();
        }
    } else if cfg!(windows) {
        let o = run1(
            "reg",
            &[
                "query",
                "HKLM\\SOFTWARE\\Microsoft\\Cryptography",
                "/v",
                "MachineGuid",
            ],
        )
        .await;
        hw = o
            .split_whitespace()
            .skip_while(|w| *w != "REG_SZ")
            .nth(1)
            .unwrap_or_default()
            .to_string();
    } else {
        for f in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
            if let Ok(s) = std::fs::read_to_string(f) {
                hw = s.trim().to_string();
                if !hw.is_empty() {
                    break;
                }
            }
        }
    }
    if hw.trim().is_empty() {
        let f = conf.join("machine-id");
        let saved = std::fs::read_to_string(&f)
            .unwrap_or_default()
            .trim()
            .to_string();
        let ok = saved.len() >= 32 && saved.chars().all(|c| c.is_ascii_hexdigit());
        let v = if ok {
            saved
        } else {
            let bytes: [u8; 32] = rand::random();
            let v = hex::encode(bytes);
            if let Err(e) = write_private(&f, format!("{v}\n").as_bytes()) {
                crate::log::line(&format!(
                    "기기 ID 를 저장하지 못했어요(이번만 쓰는 ID 로 해요): {e}"
                ));
            }
            v
        };
        hw = format!("saved:{v}");
    }
    let h = Sha256::digest(format!("pes-bridge:{hw}").as_bytes());
    hex::encode(h).chars().take(32).collect()
}

/// 이 컴퓨터 이름 · OS 판 · MAC — Node 브리지 deviceInfo 와 같은 값.
/// Node 판에서 옮겨 와도 PES 「PES 브리지 컴퓨터」 · 「내 컴퓨터」 기록(같은 기기 ID 줄을 덮어쓴다)이 비지 않게 한다.
/// 읽지 못한 칸은 빈 글자로 둔다(연결은 막지 않는다).
#[derive(Debug, Default, PartialEq)]
pub struct HostFacts {
    pub hostname: String,
    pub os_version: String,
    /// (인터페이스, 소문자 aa:bb:.. 꼴 MAC)
    pub macs: Vec<(String, String)>,
    pub primary_mac: String,
}

/// 켤 때 한 번 읽는다(명령마다 5초 상한)
pub async fn host_facts() -> HostFacts {
    let mut hostname = run1("hostname", &[]).await.trim().to_string();
    if hostname.is_empty() {
        hostname = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_default();
    }
    let os_version = if cfg!(target_os = "macos") {
        run1("/usr/bin/sw_vers", &["-productVersion"])
            .await
            .trim()
            .to_string()
    } else if cfg!(windows) {
        windows_ver(&run1("cmd", &["/C", "ver"]).await)
    } else {
        run1("uname", &["-r"]).await.trim().to_string()
    };
    let macs = if cfg!(target_os = "macos") {
        macs_networksetup(&run1("/usr/sbin/networksetup", &["-listallhardwareports"]).await)
    } else if cfg!(windows) {
        macs_getmac(&run1("getmac", &["/fo", "csv", "/nh", "/v"]).await)
    } else {
        macs_sysfs()
    };
    let primary_mac = primary(&macs);
    HostFacts {
        hostname,
        os_version,
        macs,
        primary_mac,
    }
}

/// 가상 · 내부 인터페이스(Node 판과 같은 거르기)와 감춘 주소(02:00:00:00:00:00)는 뺀다
fn keep_mac(iface: &str, mac: &str) -> bool {
    let virt = [
        "utun", "awdl", "llw", "bridge", "vmnet", "veth", "docker", "lo",
    ];
    let hidden = mac == "00:00:00:00:00:00" || mac == "02:00:00:00:00:00";
    let ok_form = mac.len() == 17
        && mac
            .split(':')
            .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()));
    ok_form && !hidden && !virt.iter().any(|v| iface.starts_with(v))
}

fn push_mac(out: &mut Vec<(String, String)>, iface: &str, mac: &str) {
    let mac = mac.trim().replace('-', ":").to_ascii_lowercase();
    if keep_mac(iface, &mac) && !out.iter().any(|(_, m)| *m == mac) && out.len() < 12 {
        out.push((iface.to_string(), mac));
    }
}

/// macOS networksetup -listallhardwareports 출력(「Device: en0」 다음 줄 「Ethernet Address: ..」)
fn macs_networksetup(out: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    let mut dev: Option<&str> = None;
    for l in out.lines() {
        let l = l.trim();
        if let Some(d) = l.strip_prefix("Device:") {
            dev = Some(d.trim());
        } else if let (Some(m), Some(d)) = (l.strip_prefix("Ethernet Address:"), dev) {
            push_mac(&mut v, d, m);
            dev = None;
        }
    }
    v
}

/// Windows getmac /fo csv /nh /v 출력("연결 이름","어댑터","실제 주소","전송 이름") — 가상 어댑터는 뺀다
fn macs_getmac(out: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for l in out.lines() {
        let cols: Vec<&str> = l
            .split("\",\"")
            .map(|c| c.trim_matches('"').trim())
            .collect();
        let (Some(name), Some(adapter), Some(mac)) = (cols.first(), cols.get(1), cols.get(2))
        else {
            continue;
        };
        let a = adapter.to_ascii_lowercase();
        if ["virtual", "vmware", "hyper-v", "loopback", "vethernet"]
            .iter()
            .any(|x| a.contains(x) || name.to_ascii_lowercase().contains(x))
        {
            continue;
        }
        push_mac(&mut v, name, mac);
    }
    v
}

/// Linux /sys/class/net/<이름>/address
fn macs_sysfs() -> Vec<(String, String)> {
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/class/net") else {
        return v;
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect();
    names.sort();
    for n in names {
        if let Ok(m) = std::fs::read_to_string(format!("/sys/class/net/{n}/address")) {
            push_mac(&mut v, &n, &m);
        }
    }
    v
}

/// 대표 MAC — en0 · eth0 · Ethernet · Wi-Fi 가 있으면 그것, 없으면 첫 번째(Node 판과 같다)
fn primary(macs: &[(String, String)]) -> String {
    let main = |i: &str| {
        let l = i.to_ascii_lowercase();
        ["en0", "eth0", "ethernet", "wi-fi", "wifi"]
            .iter()
            .any(|p| l.starts_with(p))
    };
    macs.iter()
        .find(|(i, _)| main(i))
        .or_else(|| macs.first())
        .map(|(_, m)| m.to_string())
        .unwrap_or_default()
}

/// 「Microsoft Windows [Version 10.0.22631.4460]」 → 「10.0.22631」(Node os.release() 꼴)
fn windows_ver(out: &str) -> String {
    let Some(i) = out.find(|c: char| c.is_ascii_digit()) else {
        return String::new();
    };
    let ver: String = out[i..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    ver.split('.').take(3).collect::<Vec<_>>().join(".")
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::VerifyingKey;
    use p256::ecdsa::signature::Verifier;

    #[test]
    fn create_load_sign_verify() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = DeviceKey::load_or_create(dir.path())?;
        let b = DeviceKey::load_or_create(dir.path())?;
        assert_eq!(a.public, b.public, "다시 읽어도 같은 키");
        let sig = STANDARD.decode(b.sign("pes-evidence\n1\nn\nr"))?;
        let vk = VerifyingKey::from_sec1_bytes(&STANDARD.decode(&a.public)?)?;
        let s = Signature::from_slice(&sig)?;
        vk.verify(b"pes-evidence\n1\nn\nr", &s)?;
        Ok(())
    }
    #[test]
    fn macs_from_networksetup() {
        let out = "Hardware Port: Wi-Fi\nDevice: en0\nEthernet Address: A4:83:E7:00:11:22\n\nHardware Port: Thunderbolt Bridge\nDevice: bridge0\nEthernet Address: 36:00:00:00:00:01\n\nHardware Port: USB LAN\nDevice: en7\nEthernet Address: 02:00:00:00:00:00\n\nHardware Port: Ethernet\nDevice: en1\nEthernet Address: a4:83:e7:00:11:22\n";
        let m = macs_networksetup(out);
        assert_eq!(
            m,
            vec![("en0".to_string(), "a4:83:e7:00:11:22".to_string())],
            "다리 · 감춘 주소 · 겹친 주소는 뺀다"
        );
        assert_eq!(primary(&m), "a4:83:e7:00:11:22");
    }

    #[test]
    fn macs_from_getmac() {
        let out = "\"Ethernet\",\"Intel(R) Ethernet Connection\",\"00-1A-2B-3C-4D-5E\",\"\\Device\\Tcpip_{X}\"\r\n\"vEthernet (WSL)\",\"Hyper-V Virtual Ethernet Adapter\",\"00-15-5D-00-00-01\",\"\\Device\\Tcpip_{Y}\"\r\n\"Wi-Fi 2\",\"Realtek Wireless\",\"N/A\",\"Media disconnected\"\r\n\"Wi-Fi\",\"Intel Wireless\",\"70-1A-2B-3C-4D-5F\",\"\\Device\\Tcpip_{Z}\"\r\n";
        let m = macs_getmac(out);
        assert_eq!(
            m,
            vec![
                ("Ethernet".to_string(), "00:1a:2b:3c:4d:5e".to_string()),
                ("Wi-Fi".to_string(), "70:1a:2b:3c:4d:5f".to_string())
            ]
        );
        assert_eq!(primary(&m), "00:1a:2b:3c:4d:5e");
        assert_eq!(primary(&[]), "");
    }

    #[test]
    fn windows_version_like_node() {
        assert_eq!(
            windows_ver("\r\nMicrosoft Windows [Version 10.0.22631.4460]\r\n"),
            "10.0.22631"
        );
        assert_eq!(windows_ver(""), "");
    }

    #[tokio::test]
    async fn host_facts_reads_this_computer() {
        let h = host_facts().await;
        assert!(!h.hostname.is_empty(), "컴퓨터 이름을 읽는다");
        if cfg!(target_os = "macos") {
            assert!(!h.os_version.is_empty(), "macOS 판을 읽는다");
        }
    }
}

#[cfg(test)]
mod run1_tests {
    use super::run1_result;

    /// 도우미 명령이 실패하면 까닭을 돌려준다(예전: 빈 글로 조용히 넘어감 — FIX-docs-33-22s ③)
    #[tokio::test]
    async fn helper_failures_have_reasons() {
        let missing = run1_result("/nonexistent/pes-helper", &[]).await;
        assert!(
            missing
                .as_ref()
                .is_err_and(|(e, _)| e.contains("부르지 못했어요")),
            "{missing:?}"
        );
        #[cfg(unix)]
        {
            let bad = run1_result("/bin/sh", &["-c", "echo part; echo nope >&2; exit 4"]).await;
            assert!(
                bad.as_ref().is_err_and(|(e, out)| e.contains("실패로")
                    && e.contains("nope")
                    && out == "part\n"),
                "{bad:?}"
            );
            let ok = run1_result("/bin/sh", &["-c", "echo hi"]).await;
            assert_eq!(ok, Ok("hi\n".to_string()));
        }
    }
}
