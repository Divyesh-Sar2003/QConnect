/**
 * Which of the two applications this is.
 *
 * QTONZ CONNECT (the employee application) and QTONZ CONNECT Admin are built from
 * the same source. The Admin build is made with Vite's `--mode admin` and with the
 * Rust shell's `admin` feature; both are set together by `npm run app:admin`.
 *
 * Vite replaces `import.meta.env.MODE` with a constant when it builds, so everything
 * behind `IS_ADMIN_APP` is left out of the employee application's files. The
 * commands those screens call are left out of its program as well, so this constant
 * is about what is drawn, not about what is permitted.
 */
export const IS_ADMIN_APP: boolean = import.meta.env.MODE === "admin";

export const APP_TITLE = IS_ADMIN_APP ? "QTONZ CONNECT Admin" : "QTONZ CONNECT";
