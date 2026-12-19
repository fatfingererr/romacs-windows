# Lesson 4: Query a Flight Without Waiting in Place

This lesson combines the previous ideas in one Elisp-shaped example: query a flight, let other editor work continue while the network request is pending, then publish only the newest requested result.

::: warning Teaching pseudocode
`romacs-await` and the flight helper functions below are illustrative names, not verified Romacs APIs. The lesson is about execution order and ownership, not copy-and-paste network code.
:::

## 1. The command

```lisp
(defvar my-flight-request-serial 0)

(defun my-query-flight (flight-number)
  (interactive "sFlight number: ")

  ;; A newer command invalidates older requests.
  (setq my-flight-request-serial
        (1+ my-flight-request-serial))

  (let ((request-id my-flight-request-serial)
        (request
         (my-start-flight-request flight-number)))

    (message "Querying %s ..." flight-number)

    ;; Teaching-only parking point.
    (let ((response (romacs-await request)))

      ;; Resume only to publish the latest requested result.
      (when (= request-id my-flight-request-serial)
        (with-current-buffer (get-buffer-create "*Flight Status*")
          (erase-buffer)
          (insert
           (format "Flight: %s\nStatus: %s\nETA: %s\n"
                   (my-flight-number response)
                   (my-flight-status response)
                   (my-flight-eta response))))
        (display-buffer "*Flight Status*")))))
```

A successful result might be:

```text
Flight: BR712
Status: On time
ETA: 14:35
```

## 2. Follow the execution

```text
1. Main VM runs my-query-flight
2. The command starts an external flight request
3. Elisp reaches romacs-await
4. The VM saves the turn; the host remembers its turn ID
5. The main VM handles other editor commands
6. The flight service responds
7. The host resumes the saved turn with its completion
8. Elisp continues after romacs-await
9. The main VM validates request-id and updates *Flight Status*
10. A new display snapshot is prepared
```

```text
Main VM:
Query BR712 → park → user edits → resume → display result

External:
             flight request in flight ─→ response
```

The command is not running in parallel with editing on the main VM. It yields at the explicit waiting point and resumes later.

## 3. Why check the serial?

Suppose you issue two queries:

```text
First: BR712
Second: CI100
```

The network answers in this order:

```text
CI100 arrives first
BR712 arrives second
```

Without an identity check, the late BR712 response could overwrite the newer CI100 result.

```lisp
(when (= request-id my-flight-request-serial)
  ...)
```

This condition means: **publish only if this is still the user's latest request**. The second command increments the serial, so the first result is stale when it eventually resumes.

## 4. Who owns each step?

| Step | Owner |
| --- | --- |
| Start the command and capture the request ID | Main VM |
| Perform the HTTP request | External request runtime or process |
| Save and resume the parked computation | VM and host |
| Receive unrelated keyboard input while waiting | Host |
| Execute unrelated editing commands while waiting | Main VM after the first turn parks |
| Decide whether the result is current | Main VM after resume |
| Modify `*Flight Status*` | Main VM |
| Draw the updated buffer | Presentation after a new snapshot |

The flight service never edits the result buffer directly. The host's receipt of a response does not itself prove that the result is current.

## 5. Compare with a synchronous command

A synchronous version would conceptually look like:

```lisp
(let ((response (my-flight-request-sync "BR712")))
  (display-flight-result response))
```

If the synchronous request occupies the main VM for two seconds, unrelated commands that need that VM wait too. Adding the word “park” around it would not help: the underlying operation must support asynchronous completion and the VM must allow parking at that run boundary.

## 6. Why not a worker VM?

The expensive part is waiting for a remote service, not CPU computation inside Romacs. A CPU worker would not make the network answer sooner.

If the service later returned a huge frozen dataset requiring expensive pure analysis, that separate analysis step could be a worker candidate. The main VM would still validate and apply the final result.

## 7. Try extending the example

1. Add a second result buffer per flight. Which identity should be checked before updating each one?
2. Add cancellation when a newer query starts. What still needs to happen if cancellation races with completion?
3. Add a timeout. Which layer should resume the turn, and what should the Elisp do after resume?
4. Show `Querying…` in the mode line. What interim value should remain until the newest response is valid?

## Self-check

1. Why can the user edit while `my-query-flight` is waiting?
2. Why does the BR712 result get ignored after a newer CI100 query?
3. Why cannot the external flight service update `*Flight Status*` directly?
4. Why does this example use parking rather than a CPU worker?

Return to the [tutorial home](/tutorial/) or read [Turns and Waits](/architecture/runtime/turns-and-waits) for the architecture contract.
