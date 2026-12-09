Test-only TLS material for `aeris-net` unit tests: a throwaway CA (private key deleted after
signing) and a `localhost`/`127.0.0.1` server certificate signed by it. Trusted only through
`Policy::extra_roots` in tests; never shipped or trusted by the browser.
