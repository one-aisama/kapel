"""Local machine config of the bootstrap tools: ~/.config/build-manager/config.toml (override: env BM_CONFIG).
Optional keys: limiter (list, command prefix), limiter_env (table), limiter_busy_code (int, default 78),
forbidden_words (list of words the repository must not contain). The file lives outside the repository."""
import os
import tomllib

DEFAULT_BUSY_CODE = 78


def path():
    return os.environ.get("BM_CONFIG") or os.path.expanduser("~/.config/build-manager/config.toml")


def load():
    p = path()
    if not os.path.exists(p):
        return {}
    with open(p, "rb") as f:
        return tomllib.load(f)


def limiter():
    """Return (command prefix list, env table, busy exit code). An empty prefix means: run heavy steps directly."""
    c = load()
    return (list(c.get("limiter", [])), {str(k): str(v) for k, v in c.get("limiter_env", {}).items()},
            int(c.get("limiter_busy_code", DEFAULT_BUSY_CODE)))


def forbidden_words():
    return [str(w) for w in load().get("forbidden_words", []) if str(w).strip()]
