import { relay } from "./counters/relay.mjs";

// Vercel runs this only for event requests. Documentation and chat assets
// are still static files served directly from Zola's output.
export const config = { runtime: "nodejs", matcher: "/_events/:path*" };

export default function middleware(request) {
  return relay(request);
}
