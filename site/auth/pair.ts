interface PairingPage {
  location: Pick<Location, "hash" | "pathname">;
  history: Pick<History, "replaceState">;
  status: Pick<HTMLElement, "textContent">;
  form: Pick<HTMLFormElement, "action" | "requestSubmit">;
  pairing: Pick<HTMLInputElement, "value">;
}

function pairingPage(): PairingPage {
  return {
    location,
    history,
    status: document.querySelector("#status")!,
    form: document.querySelector("form")!,
    pairing: document.querySelector<HTMLInputElement>('input[name="pairing"]')!,
  };
}

// Keep the pairing code out of request URLs and remove it before navigation.
export function startPairing(relayOrigin: string, page = pairingPage()) {
  const { location, history, status, form, pairing } = page;
  const code = location.hash.slice(1);
  if (location.hash) history.replaceState(null, "", location.pathname);
  if (!/^[0-9A-HJKMNP-TV-Z]{5}-?[0-9A-HJKMNP-TV-Z]{5}$/i.test(code)) {
    status.textContent =
      "Invalid sign-in link. Scan the QR code or enter the complete URL shown on your reader.";
    return;
  }
  if (!relayOrigin) {
    status.textContent = "Sign-in is unavailable. Try again later.";
    return;
  }

  form.action = new URL("/start", relayOrigin).href;
  pairing.value = code.replace("-", "").toUpperCase();
  form.requestSubmit();
}
