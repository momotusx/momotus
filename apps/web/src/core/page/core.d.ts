/** The wasm-bindgen glue scripts/build-page-core.sh writes; vite.config.ts resolves it in the page build. */
declare module "mq-page-core" {
  export default function init(): Promise<unknown>;
  export function open(config: string): string;
  export function serve(path: string): Promise<unknown>;
  export function send(socket: number, json: string): void;
  export function onMessage(callback: (socket: number, json: string | null) => void): void;
  export function fire(id: number): void;
  export function fetched(id: number, response: string): void;
  export function resolved(id: number, addresses: string): void;
}
