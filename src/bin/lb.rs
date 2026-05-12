use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use tokio::net::{TcpListener, TcpStream, UnixStream};

static RR: AtomicUsize = AtomicUsize::new(0);

// Round-robin TCP-in proxy. Backends podem ser caminhos Unix (comeca com /) ou
// host:port TCP — escolha por entrada em BACKENDS (CSV). Unix sockets em tmpfs
// economizam ~40-60µs por request vs TCP loopback.
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let bind = std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:9999".into());
    let backends_env = std::env::var("BACKENDS")
        .unwrap_or_else(|_| "/sock/api1.sock,/sock/api2.sock".into());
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

async fn proxy(mut client: TcpStream, backend: &'static str) {
    if backend.starts_with('/') {
        let mut be = match UnixStream::connect(backend).await {
            Ok(s) => s,
            Err(_) => return,
        };
        let _ = tokio::io::copy_bidirectional(&mut client, &mut be).await;
    } else {
        let mut be = match TcpStream::connect(backend).await {
            Ok(s) => s,
            Err(_) => return,
        };
        let _ = be.set_nodelay(true);
        let _ = tokio::io::copy_bidirectional(&mut client, &mut be).await;
    }
}
