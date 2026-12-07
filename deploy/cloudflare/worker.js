export default {
  fetch(request, env) {
    const url = new URL(request.url);
    const origin = new URL(env.CLOUD_RUN_ORIGIN);
    url.protocol = origin.protocol;
    url.host = origin.host;
    const upstream = new Request(url, request);
    upstream.headers.set("Host", url.host);
    return fetch(upstream, { redirect: "manual" });
  },
};
