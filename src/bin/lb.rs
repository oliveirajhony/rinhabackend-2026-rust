use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use tokio::net::{TcpListener, TcpStream};

static RR: AtomicUsize = AtomicUsize::new(0);

// Round-robin TCP proxy. Per accepted client connection, opens one backend
// connection (no pooling) and shuttles bytes both ways via copy_bidirectional.
// k6 keeps connections alive for the whole test, so one backend connection
// serves many HTTP requests — no per-request handshake cost.
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let bind = std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:9999".into());
    let backends_env = std::env::var("BACKENDS")
        .unwrap_or_else(|_| "api1:8080,api2:8080".into());
    let leaked: Vec<&'static str> = backends_env
        .split(',')
        .map(|s| {
            let s = s.trim().to_string();
            Box::leak(s.into_boxed_str()) as &str
        })
        .collect();
    let backends: &'static [&'static str] = Box::leak(leaked.into_boxed_slice());
    assert!(!backends.is_empty(), "BACKENDS env var must have at least one entry");

    let listener = TcpListener::bind(&bind).await.unwrap();
    eprintln!("lb: listening on {bind}, backends={backends:?}");

    loop {
        let (client, _) = match listener.accept().await {
            Ok(p) => p,
            Err(_) => continue,
        };
        let _ = client.set_nodelay(true);
        let backend = backends[RR.fetch_add(1, Relaxed) % backends.len()];
        tokio::spawn(proxy(client, backend));
    }
}

async fn proxy(mut client: TcpStream, backend_addr: &'static str) {
    let mut backend = match TcpStream::connect(backend_addr).await {
        Ok(s) => s,
        Err(_) => return,
    };
    let _ = backend.set_nodelay(true);
    let _ = tokio::io::copy_bidirectional(&mut client, &mut backend).await;
}
