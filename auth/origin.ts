export function authOrigin(value: string | undefined) {
  if (
    !value ||
    !URL.canParse(value) ||
    !value.startsWith("https://") ||
    new URL(value).origin !== value
  ) {
    throw new Error(
      "Set LICHESS_INK_AUTH_ORIGIN to a bare HTTPS origin or build through mise.",
    );
  }
  return value;
}

if (import.meta.main) authOrigin(process.env.LICHESS_INK_AUTH_ORIGIN);
