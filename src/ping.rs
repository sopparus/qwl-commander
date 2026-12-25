//! Native QuakeWorld round trips to the game and proxy endpoints from
//! /pings/targets. qwfwd's SVC_Ping sends a one-byte A2A_ACK.
use crate::rows;
use serde_json::{Value, json};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};
use std::{io, thread};

const PROBES: usize = 10;
const TIMEOUT: Duration = Duration::from_secs(1);
const PING: &[u8] = b"\xff\xff\xff\xffk\n";

// QuakeWorld servers speak IPv4. Use IPv6 only for hosts without an A record.
fn pick(addrs: impl Iterator<Item = SocketAddr>) -> Option<SocketAddr> {
    let addrs: Vec<_> = addrs.collect();
    addrs
        .iter()
        .find(|a| a.is_ipv4())
        .or(addrs.first())
        .copied()
}

fn measure(host: &str, port: u16) -> io::Result<Vec<f64>> {
    let addr = pick((host, port).to_socket_addrs()?).ok_or(io::ErrorKind::AddrNotAvailable)?;
    let socket = || -> io::Result<UdpSocket> {
        let s = UdpSocket::bind(if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })?;
        s.connect(addr)?;
        s.set_read_timeout(Some(TIMEOUT))?;
        Ok(s)
    };
    let mut sock = socket()?;
    let mut times = Vec::new();
    for i in 0..PROBES {
        if i != 0 {
            thread::sleep(Duration::from_millis(50));
        }
        let mut reply = [0; 32];
        let start = Instant::now();
        sock.send(PING)?;
        let result = sock.recv(&mut reply);
        let elapsed = start.elapsed();
        if matches!(result, Ok(1)) && reply[0] == b'l' && elapsed <= TIMEOUT {
            if i != 0 {
                times.push(elapsed.as_secs_f64() * 1000.);
            }
        } else {
            // A2A_ACK has no transaction ID. Change source port on loss so a
            // delayed ACK cannot be attributed to the next packet.
            sock = socket()?;
        }
    }
    Ok(times)
}

// Same warm-up, sample threshold and precision as frontend/src/lib/stunPing.ts.
fn median(times: &mut [f64]) -> Option<f64> {
    if times.len() < 5 {
        return None;
    }
    times.sort_by(f64::total_cmp);
    let mid = (times[(times.len() - 1) / 2] + times[times.len() / 2]) / 2.;
    Some((mid * 10.).round() / 10.)
}

pub fn sweep(targets: &Value) -> Result<Value, String> {
    let mut data = json!({"results":[],"proxies":[]});
    thread::scope(|scope| {
        let mut jobs = vec![];
        for (src, dest, id) in [
            ("targets", "results", "region"),
            ("proxies", "proxies", "proxy_id"),
        ] {
            let entries = rows(&targets[src]);
            if entries.len() > 64 {
                return Err("Too many ping targets".into());
            }
            for t in entries {
                let host = t["host"].as_str().ok_or("Missing ping host")?;
                let port = t["port"]
                    .as_u64()
                    .and_then(|p| u16::try_from(p).ok())
                    .ok_or("Invalid UDP port")?;
                let job=thread::Builder::new().stack_size(256*1024).spawn_scoped(scope,move ||{
                    let mut times=measure(host,port).unwrap_or_default();
                    let ms=median(&mut times);
                    json!({ (id):t[id], "median_ms":ms, "replies":times.len(), "probes":PROBES-1 })
                }).map_err(|e|e.to_string())?;
                jobs.push((dest, job));
            }
        }
        for (dest, job) in jobs {
            data[dest]
                .as_array_mut()
                .unwrap()
                .push(job.join().map_err(|_| "UDP measurement failed")?);
        }
        Ok::<(), String>(())
    })?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefers_ipv4() {
        let v6: SocketAddr = "[::1]:1".parse().unwrap();
        let v4: SocketAddr = "127.0.0.1:1".parse().unwrap();
        assert_eq!(pick([v6, v4].into_iter()), Some(v4));
        assert_eq!(pick([v6].into_iter()), Some(v6));
        assert_eq!(pick([].into_iter()), None);
    }
    #[test]
    fn median_with_loss() {
        assert_eq!(median(&mut [3., 80., 2., 1.]), None);
        assert_eq!(median(&mut [3., 80., 2., 1., 4., 5.]), Some(3.5));
        assert_eq!(median(&mut [2., 80., 1., 3.12, 9.]), Some(3.1));
    }
    #[test]
    fn native_udp_ignores_invalid_acks_and_warmup() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let port = server.local_addr().unwrap().port();
        let echo = thread::spawn(move || {
            for i in 0..PROBES {
                let mut packet = [0; 20];
                let (n, from) = server.recv_from(&mut packet).unwrap();
                assert_eq!(&packet[..n], b"\xff\xff\xff\xffk\n");
                thread::sleep(Duration::from_millis(4));
                server
                    .send_to(if i == 1 { b"?" } else { b"l" }, from)
                    .unwrap();
            }
        });
        let result =
            sweep(&json!({"targets":[{"host":"127.0.0.1","region":"se","port":port}]})).unwrap();
        echo.join().unwrap();
        assert_eq!(result["results"][0]["replies"], 8);
        assert_eq!(result["results"][0]["probes"], 9);
        assert!(result["results"][0]["median_ms"].as_f64().unwrap() >= 3.);
    }
}
