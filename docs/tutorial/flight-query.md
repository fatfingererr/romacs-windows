# Lesson 4: Query a Flight Without Waiting in Place

This lesson combines the previous ideas using the verified `url-retrieve` API: start an asynchronous request and let the original command finish. Editing continues during the network wait; the main VM later runs a completion callback and publishes only the newest requested result.

::: info Scope of the example
The command accepts a flight-status service URL and places the raw HTTP response in `*Flight Status*`. The actual endpoint, authentication, and response format belong to the flight service; this lesson does not invent a flight-data parser.
:::

## 1. A command you can study directly

```lisp
(require 'url)

(defvar my-flight-request-serial 0)

(defun my-query-flight (url)
  (interactive "sFlight status URL: ")
  (setq my-flight-request-serial
        (1+ my-flight-request-serial))
  (let ((request-id my-flight-request-serial))
    (message "Querying flight status ...")
    (url-retrieve
     url
     (lambda (status id)
       (when (= id my-flight-request-serial)
         (if (plist-get status :error)
             (message "Flight query failed: %S"
                      (plist-get status :error))
           (let ((response (current-buffer)))
             (with-current-buffer (get-buffer-create "*Flight Status*")
               (erase-buffer)
               (insert-buffer-substring response)
               (goto-char (point-min)))
             (display-buffer "*Flight Status*")))))
     (list request-id))))
```

Every function here is real:

- `url-retrieve` starts an asynchronous request and invokes a callback on completion.
- The callback's first argument is `status`; its `id` argument comes from the third argument to `url-retrieve`, `CBARGS`, which receives `(list request-id)`.
- `plist-get` checks `:error`. On success, the callback's current buffer is the response buffer.
- `insert-buffer-substring` copies the response into the result buffer, and `display-buffer` shows it.

This example **does not park the original command**. The original command finishes when `url-retrieve` returns; the completion callback runs later.

## 2. Follow the execution

```text
1. Main VM runs my-query-flight
2. url-retrieve starts an external HTTP request
3. The original command ends; no waiting turn is retained
4. The main VM handles other editor commands
5. The flight service responds
6. The main VM runs the completion callback at an appropriate boundary
7. The callback validates request-id and updates *Flight Status*
8. A new display snapshot is prepared
```

```text
Main VM:
Start query → command ends → user edits → run callback → display result

External:
              HTTP request in flight ─→ response
```

The original command and editing commands do not run in parallel on the main VM. Network work happens externally, and the callback is sequenced with other main-VM work.

## 3. Why check the serial?

Suppose you issue two queries:

```text
First: the status URL for BR712
Second: the status URL for CI100
```

The network answers in this order:

```text
CI100 arrives first
BR712 arrives second
```

Without an identity check, the late BR712 response could overwrite the newer CI100 result.

```lisp
(when (= id my-flight-request-serial)
  ...)
```

This condition means: **publish only if this is still the user's latest request**. The second command increments the serial, so the first response is stale by the time its callback runs. `CBARGS` carries each request's own `request-id` into its callback without relying on a captured lexical closure.

## 4. Who owns each step?

| Step | Owner |
| --- | --- |
| Start the command and create the request ID | Main VM |
| Perform the HTTP request | URL request runtime and external process |
| Receive unrelated keyboard input while waiting | Host |
| Execute unrelated editing commands while waiting | Main VM after the original command ends |
| Decide whether the result is current | Main VM running the callback |
| Modify `*Flight Status*` | Main VM |
| Draw the updated buffer | Presentation after a new snapshot |

The flight service never edits the result buffer directly. The host's receipt of a response does not itself prove that the result is current.

## 5. Compare with a synchronous command

Romacs also provides the real synchronous interface `url-retrieve-synchronously`:

```lisp
(let ((response (url-retrieve-synchronously url nil nil 10)))
  (when response
    (with-current-buffer response
      (goto-char (point-min))
      (message "%s" (buffer-string)))))
```

The final `10` is the timeout in seconds. Its wait loop uses `accept-process-output`; in a parkable turn, these supported waiting points can automatically park so the host can run other work. This is not a guarantee of non-blocking behavior in every context: the current run must permit parking, and the program still keeps the original command alive to wait for the response.

The main example uses the simpler asynchronous callback model: the original command ends, so its turn need not be saved and resumed.

## 6. Why not a worker VM?

The expensive part is waiting for a remote service, not CPU computation inside Romacs. A CPU worker would not make the network answer sooner, and the main example does not need to park the original command either.

If the service later returned a huge frozen dataset requiring expensive pure analysis, that separate analysis step could use `isolate-spawn`. The main VM would still validate and apply the final result.

## 7. Try extending the example

1. Keep a separate result buffer per query. Which identity should be checked before updating each one?
2. Cancel the old request when a newer query starts. Why is the serial check still necessary if cancellation races with completion?
3. Add a timeout and clean up failed response buffers. Which layer should own each action?
4. Show `Querying…` in the mode line. What interim value should remain until the newest response is valid?

## Self-check

1. Why can the original command finish after `url-retrieve` starts the request?
2. Why does the BR712 result get ignored after a newer CI100 query?
3. Why cannot the external flight service update `*Flight Status*` directly?
4. Why does the main example need neither a worker VM nor a parked original command?

Return to the [tutorial home](/tutorial/) or read [Turns and Waits](/architecture/runtime/turns-and-waits) for the architecture contract.
