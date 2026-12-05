"""Private accounts, constant-work login checks, expiring in-memory sessions."""
from collections import deque
from dataclasses import dataclass
import hashlib
import hmac
import json
import os
from pathlib import Path
import re
import secrets
import tempfile
from threading import Lock
from time import monotonic

from store import Invalid, private

ROLES = ('viewer', 'maintainer')
ROUNDS = 600_000
SESSION_SECONDS = 8 * 3600
VALID_USER = re.compile(r'[A-Za-z0-9_.-]{1,48}\Z')


def digest(password, salt):
    return hashlib.pbkdf2_hmac('sha256', password.encode(), bytes.fromhex(salt), ROUNDS).hex()


def accounts(path, allow_missing=False):
    try:
        private(path)
    except FileNotFoundError:
        if allow_missing:
            return {}
        raise
    if path.stat().st_size > 32768:
        raise Invalid('账号文件太大。')
    try:
        data = json.loads(path.read_text(encoding='utf-8'))
        if not isinstance(data, dict) or len(data) > 100 or any(
            not VALID_USER.fullmatch(name) or entry['role'] not in ROLES
            or not re.fullmatch('[0-9a-f]{32}', entry['salt'])
            or not re.fullmatch('[0-9a-f]{64}', entry['hash']) for name, entry in data.items()
        ):
            raise ValueError
        return data
    except (ValueError, TypeError, KeyError):
        raise Invalid('账号文件格式无效。') from None


def set_account(path, user, role=None, password=None):
    if not VALID_USER.fullmatch(user) or (role is not None and role not in ROLES):
        raise Invalid('账号须为 1–48 位英文字母、数字、点、横线或下划线，且角色有效。')
    data = accounts(path, allow_missing=True)
    if role is None:
        if data.pop(user, None) is None:
            raise Invalid('账号不存在。')
    else:
        if not 12 <= len(password) <= 256:
            raise Invalid('密码长度须为 12–256 字。')
        if user not in data and len(data) >= 100:
            raise Invalid('账号数已达上限。')
        salt = secrets.token_hex(16)
        data[user] = dict(role=role, salt=salt, hash=digest(password, salt))
    with tempfile.NamedTemporaryFile('w', encoding='utf-8', dir=path.parent, delete=False) as f:
        temporary = Path(f.name)
        try:
            json.dump(data, f, indent=2)
            f.flush()
            os.fsync(f.fileno())
            os.replace(temporary, path)
        finally:
            temporary.unlink(missing_ok=True)


@dataclass(frozen=True)
class Session:
    user: str
    role: str
    account_hash: str
    csrf: str
    expires: float


class Sessions:
    def __init__(self, path):
        self.path = path
        self.lock = Lock()
        self.sessions = {}
        self.attempts = deque()

    def get(self, token):
        with self.lock:
            session = self.sessions.get(token)
        if session:
            entry = accounts(self.path).get(session.user)
            if session.expires <= monotonic() or not entry or (entry['role'], entry['hash']) != (session.role, session.account_hash):
                self.logout(token)
                return None
        return session

    def logout(self, token):
        with self.lock:
            self.sessions.pop(token, None)

    def login(self, user, password, old):
        with self.lock:
            now = monotonic()
            while self.attempts and self.attempts[0] <= now - 60:
                self.attempts.popleft()
            if len(self.attempts) >= 20:
                return 'limited', None
            self.attempts.append(now)
        entry = accounts(self.path).get(user)
        salt = entry['salt'] if entry else '00' * 16
        expected = entry['hash'] if entry else '00' * 32
        if not hmac.compare_digest(digest(password, salt), expected) or not entry:
            return 'invalid', None
        with self.lock:
            self.sessions = {key: value for key, value in self.sessions.items() if value.expires > now and key != old}
            if len(self.sessions) >= 500:
                self.sessions.pop(next(iter(self.sessions)))
            token = secrets.token_urlsafe(32)
            self.sessions[token] = Session(user, entry['role'], entry['hash'], secrets.token_urlsafe(32), now + SESSION_SECONDS)
            return 'ok', token
