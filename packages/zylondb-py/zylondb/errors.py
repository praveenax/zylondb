class ZylonError(Exception):
    """Typed error raised by ZylonDB native operations."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(message)
        self.code = code
        self.message = message

    def __repr__(self) -> str:
        return f"ZylonError(code={self.code!r}, message={self.message!r})"
