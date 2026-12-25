use mycelium_control::test_support::config::PublicFetchRouting;
use url::Url;
use mycelium_control::test_support::outbound::*;

#[tokio::test]
async fn the_client_refuses_a_metadata_address_written_as_an_ip() {
    let error = mycelium_control::test_support::traces::send(client().unwrap().get("http://169.254.169.254/latest/meta-data/")).await.unwrap_err();

    assert!(format!("{error:?}").contains("metadata"), "{error:?}");
}

#[tokio::test]
async fn the_client_refuses_a_link_local_ipv6_address() {
    let error = mycelium_control::test_support::traces::send(client().unwrap().get("http://[fe80::1]/")).await.unwrap_err();

    assert!(format!("{error:?}").contains("metadata"), "{error:?}");
}

#[tokio::test]
async fn the_client_still_reaches_loopback_and_does_not_follow_redirects() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buffer = [0u8; 1024];
        let read = stream.read(&mut buffer).await.unwrap();
        assert!(read > 0);
        stream.write_all(b"HTTP/1.1 307 Temporary Redirect\r\nlocation: http://169.254.169.254/\r\ncontent-length: 0\r\n\r\n").await.unwrap();
    });

    let response = mycelium_control::test_support::traces::send(client().unwrap().get(format!("http://127.0.0.1:{port}/"))).await.unwrap();

    assert_eq!(response.status().as_u16(), 307);
}

#[test]
fn link_local_unspecified_and_mapped_metadata_addresses_are_refused_but_lan_addresses_are_not() {
    for refused in ["169.254.169.254", "0.0.0.0", "fe80::1", "fd00:ec2::254", "::ffff:169.254.169.254"] {
        assert!(refused_address(refused.parse().unwrap()), "{refused}");
    }

    for allowed in ["127.0.0.1", "192.168.1.20", "10.0.0.5", "100.64.0.1", "::1", "fd12::1", "93.184.216.34"] {
        assert!(!refused_address(allowed.parse().unwrap()), "{allowed}");
    }
}

#[test]
fn the_public_guard_refuses_private_loopback_and_embedded_private_addresses_but_allows_public_ones() {
    let refused = ["127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.20", "100.64.0.1", "0.1.2.3", "198.18.0.1", "::1", "fd12::1", "::ffff:192.168.1.20", "169.254.169.254", "2002:c0a8:0114::1", "64:ff9b::c0a8:0114"];
    let allowed = ["93.184.215.14", "2001:db8::1"];

    for address in refused {
        assert!(refused_public_address(address.parse().unwrap()), "{address}");
    }

    for address in allowed {
        assert!(!refused_public_address(address.parse().unwrap()), "{address}");
    }
}

#[tokio::test]
async fn a_proxy_in_the_environment_does_not_carry_a_guarded_request_past_the_address_checks() {
    let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    let contacted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let noticed = contacted.clone();

    tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;

        while let Ok((mut stream, _)) = proxy.accept().await {
            noticed.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await;
        }
    });

    for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        unsafe { std::env::set_var(name, &proxy_url) };
    }

    for name in ["NO_PROXY", "no_proxy"] {
        unsafe { std::env::remove_var(name) };
    }

    let public = public_client(&PublicFetchRouting::default()).unwrap();
    let refused = mycelium_control::test_support::traces::send(public.get("https://localhost/")).await.unwrap_err();
    let _ = mycelium_control::test_support::traces::send(client().unwrap().get("http://metadata.example.test/")).await;

    assert!(was_refused(&refused), "{refused:?}");
    assert!(!contacted.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn the_public_client_refuses_loopback_by_literal_and_by_name() {
    let client = public_client(&PublicFetchRouting::default()).unwrap();

    for address in ["https://127.0.0.1/", "https://localhost/", "https://[::1]/"] {
        let error = mycelium_control::test_support::traces::send(client.get(address)).await.unwrap_err();

        assert!(was_refused(&error), "{address}: {error:?}");
    }
}

#[tokio::test]
async fn the_public_client_refuses_plain_http() {
    let error = mycelium_control::test_support::traces::send(public_client(&PublicFetchRouting::default()).unwrap().get("http://example.com/")).await.unwrap_err();

    assert!(error.is_builder() || error.to_string().contains("https"), "{error:?}");
}

#[tokio::test]
async fn following_redirects_stops_before_requesting_a_hop_the_check_rejects_and_returns_the_chain_it_followed() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = requests.clone();

    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 1024];
            let read = stream.read(&mut buffer).await.unwrap();
            let first = String::from_utf8_lossy(&buffer[..read]).lines().next().unwrap_or_default().to_string();

            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

            let answer = match () {
                _ if first.contains("/start") => "HTTP/1.1 302 Found\r\nlocation: /middle\r\ncontent-length: 0\r\n\r\n".to_string(),
                _ if first.contains("/middle") => format!("HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:{port}/final\r\ncontent-length: 0\r\n\r\n"),
                _ => "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n".to_string(),
            };

            stream.write_all(answer.as_bytes()).await.unwrap();
        }
    });

    let start = format!("http://127.0.0.1:{port}/start");
    let rejected = get_following_redirects(&client().unwrap(), &start, |hop| if hop.path() == "/final" { Err(hop.to_string()) } else { Ok(()) }).await;

    match rejected {
        Err(Stopped::Refused(hop)) => assert!(hop.ends_with("/final"), "{hop}"),
        _ => panic!("the rejected hop was followed"),
    }

    assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 2);

    let accepted = get_following_redirects(&client().unwrap(), &start, |_| Ok::<(), ()>(())).await.ok().unwrap();
    let paths: Vec<&str> = accepted.chain.iter().map(Url::path).collect();

    assert_eq!(paths, ["/start", "/middle", "/final"]);
    assert_eq!(accepted.response.status().as_u16(), 200);
}
