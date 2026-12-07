window.benchLog = function benchLog(payload) {
  try {
    return fetch('/log', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
      keepalive: true
    }).catch(function () {});
  } catch (_) {
    return Promise.resolve();
  }
};
