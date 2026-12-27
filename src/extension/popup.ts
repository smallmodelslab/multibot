/// <reference types="chrome" />

// What the bot does in Chrome and where what it reads goes, and the button that
// allows it; then whether Multibot is connected and at work, and the button that
// stops it in Chrome, or lets it go on.

const statusLine = document.querySelector<HTMLParagraphElement>("#status")!;
const toggle = document.querySelector<HTMLButtonElement>("#toggle")!;
const consent = document.querySelector<HTMLDivElement>("#consent")!;
const allow = document.querySelector<HTMLButtonElement>("#allow")!;

type State = {
  allowed: boolean;
  connected: boolean;
  stopped: boolean;
  tabs: number;
  error?: string;
};

const show = ({ allowed, connected, error, stopped, tabs }: State) => {
  consent.hidden = allowed;
  statusLine.hidden = !allowed;
  statusLine.textContent = error
    ? error
    : !connected
      ? "Open Multibot on this computer. Chrome connects to it by itself."
      : stopped
        ? "Stopped. Its tabs stay as they were."
        : tabs
          ? `Using ${tabs === 1 ? "1 tab" : `${tabs} tabs`} of its own.`
          : "Connected. Multibot opens tabs of its own when it needs them.";
  toggle.hidden = !allowed || !connected;
  toggle.textContent = stopped ? "Let it go on" : "Stop";
};

const ask = async (message: string) =>
  show((await chrome.runtime.sendMessage(message)) as State);

toggle.onclick = () =>
  void ask(toggle.textContent === "Stop" ? "stop" : "go on");
allow.onclick = () => void ask("allow");
void ask("connect");
setInterval(() => void ask("status"), 1000);
