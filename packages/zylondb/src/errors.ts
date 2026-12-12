export type ZylonErrorCode =
  | "LOCKED"
  | "NOT_FOUND"
  | "ALREADY_EXISTS"
  | "INVALID_INPUT"
  | "CORRUPT_DATA"
  | "UNIQUE_VIOLATION"
  | "VERSION_CONFLICT"
  | "IO_ERROR"
  | "CLOSED"
  | "NATIVE_ERROR";

export class ZylonError extends Error {
  readonly code: ZylonErrorCode;

  constructor(code: ZylonErrorCode, message: string) {
    super(message);
    this.name = "ZylonError";
    this.code = code;
  }
}
