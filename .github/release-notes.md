## install

### linux / macos (reap)

```sh
reap install github.com/khimaros/fake-openai
```

### manual

download the archive for your platform from the assets below, verify checksums, and extract:

```sh
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf fake-openai-<version>-<target>.tar.gz
```

## quick start

```sh
fake-openai --version
fake-openai --port 0
# prints: base_url=http://127.0.0.1:<port>/v1
curl http://127.0.0.1:<port>/v1/models
```
