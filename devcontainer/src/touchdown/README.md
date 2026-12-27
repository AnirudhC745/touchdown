# Touchdown in a dev container

```json
"features": {
    "ghcr.io/deepvariance/features/touchdown:1": {}
}
```

It installs [Touchdown](https://github.com/deepvariance/touchdown), git and `bubblewrap`, on images with `apt-get`, `apk` or `dnf`.

| Option | Default | |
|---|---|---|
| `version` | `latest` | A version such as `0.7.0` |

## The sandbox

Touchdown runs commands and tests in a sandbox of its own, made by `bubblewrap`. Containers often do not allow that. `touchdown doctor` says whether it works in yours. What changes without it is in [Security](https://github.com/deepvariance/touchdown/blob/main/docs/security.md); `touchdown ref` then says NO CALL when nobody is there to allow the tests.

This feature does not loosen the container by itself, because that is your decision.
