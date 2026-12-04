;;; romacs-browser-adblock-tests.el --- Ad blocking tests  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; Pure unit tests for host extraction, badges, and keybindings plus real-CEF
;; tests against a local loopback HTTP server covering network blocking,
;; main-world and trusted scriptlets, CSP-safe cosmetic CSS, navigation and
;; cross-host redirects, per-site toggle, and file:// background refresh.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-browser-mode)

(declare-function romacs-browser-page-state "prims/browser.rs" (id))
(declare-function romacs-browser--go "prims/browser.rs" (id how))
(declare-function romacs--idle-round "prims/keyboard.rs" (&optional auto-save))

(defconst romacs-browser-adblock-tests--server-script
  "import http.server, socket, sys
log_path = sys.argv[1]
class DualServer(http.server.ThreadingHTTPServer):
    address_family = socket.AF_INET6
    def server_bind(self):
        self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0)
        super().server_bind()
class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_GET(self):
        host = (self.headers.get('Host') or '').split(':')[0]
        with open(log_path, 'a', encoding='utf-8') as f:
            f.write(f'{host} {self.path}\\n')
        port = self.server.server_port
        if self.path == '/to-localhost':
            self.send_response(302)
            self.send_header('Location', f'http://localhost:{port}/dest')
            self.end_headers()
            return
        if self.path == '/redir-sub.js':
            self.send_response(302)
            self.send_header('Location', f'http://localhost:{port}/ok.js')
            self.end_headers()
            return
        routes = {
            '/sub-redir-page': (
                'text/html; charset=utf-8',
                \"<!doctype html><title>SubRedir</title>\"
                \"<script src='/redir-sub.js'></script>\"
                \"<script src='/ad.js'></script>\"
                \"<div id='ad-box'>AD</div>\"
            ),
            '/page': (
                'text/html; charset=utf-8',
                \"<!doctype html><title>Page1</title>\"
                \"<script src='/ad.js'></script><script src='/ok.js'></script>\"
                \"<div id='ad-box'>AD</div><a id='next' href='/page2'>Next</a>\"
                \"<a id='redir' href='/to-localhost'>Redir</a>\"
                \"<script>window.__seenMain = window.__adFlag || 'missing';\"
                \"window.__seenTrusted = window.__trustedFlag || 'missing';</script>\"
            ),
            '/page2': (
                'text/html; charset=utf-8',
                \"<!doctype html><title>Page2</title>\"
                \"<div id='ad-box'>AD2</div>\"
                \"<script>window.__seenMain = window.__adFlag || 'missing';</script>\"
            ),
            '/dest': (
                'text/html; charset=utf-8',
                \"<!doctype html><title>LocalDest</title>\"
                \"<div id='local-ad'>LOCAL</div>\"
                \"<script>window.__seenLocal = window.__localFlag || 'missing';</script>\"
            ),
            '/refresh-page': (
                'text/html; charset=utf-8',
                \"<!doctype html><title>Refresh</title>\"
                \"<script src='/ad.js'></script><script src='/ad2.js'></script>\"
            ),
            '/ad.js': ('application/javascript', 'window.__adLoaded = true;'),
            '/ad2.js': ('application/javascript', 'window.__ad2Loaded = true;'),
            '/ok.js': ('application/javascript', 'window.__okLoaded = true;'),
        }
        ctype, body = routes.get(self.path, ('text/plain', 'not found'))
        self.send_response(200 if self.path in routes else 404)
        self.send_header('Content-Type', ctype)
        if ctype.startswith('text/html'):
            self.send_header('Content-Security-Policy', \"style-src 'none'\")
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        self.wfile.write(body.encode('utf-8'))
srv = DualServer(('::', 0), Handler)
print(srv.server_port, flush=True)
srv.serve_forever()
"
  "Python script for the local dual-stack loopback HTTP test server.")

(defun romacs-browser-adblock-tests--cef-helper ()
  "Return the real `romacs-browser' helper path if present, else nil."
  (let* ((named (getenv "ROMACS_BROWSER_TEST_HELPER"))
         (helper (if (member named '(nil ""))
                     (expand-file-name "romacs-browser" invocation-directory)
                   named)))
    (and (file-regular-p helper) (file-executable-p helper) helper)))

(defun romacs-browser-adblock-tests--start-server (log-file)
  "Start the loopback HTTP test server logging to LOG-FILE; return (PROC . PORT)."
  (let* ((port-file (concat log-file ".port"))
         (proc (start-process
                "adblock-http" nil "python3" "-c"
                (concat "import sys\n"
                        "open(sys.argv[2], 'w').close()\n"
                        (replace-regexp-in-string
                         "print(srv.server_port, flush=True)"
                         "open(sys.argv[2], 'w').write(str(srv.server_port))"
                         romacs-browser-adblock-tests--server-script t t))
                log-file port-file))
         (deadline (+ (float-time) 10.0))
         port)
    (while (and (null port) (< (float-time) deadline))
      (when (file-exists-p port-file)
        (let ((text (with-temp-buffer (insert-file-contents port-file) (string-trim (buffer-string)))))
          (when (string-match-p "\\`[0-9]+\\'" text)
            (setq port (string-to-number text)))))
      (unless port (sleep-for 0.02)))
    (unless port
      (delete-process proc)
      (error "Loopback test server did not report a port"))
    (cons proc port)))

(defun romacs-browser-adblock-tests--read-log (log-file)
  "Return lines recorded in LOG-FILE."
  (if (file-exists-p log-file)
      (with-temp-buffer (insert-file-contents log-file) (split-string (buffer-string) "\n" t))
    nil))

(defun romacs-browser-adblock-tests--eval (page expr)
  "Evaluate JavaScript EXPR in PAGE and return its value."
  (plist-get (plist-get (romacs-browser-call page "Runtime.evaluate"
                                             (list :expression expr :returnByValue t) 10)
                        :result)
             :value))

(defmacro romacs-browser-adblock-tests--with-cef (&rest body)
  "Run BODY with a fresh real-CEF helper and local HTTP server.
Binds `dir', `port', and `log-file' for BODY."
  (declare (indent 0))
  `(let* ((helper (romacs-browser-adblock-tests--cef-helper))
          (dir (make-temp-file "romacs-adblock-test" t))
          (log-file (expand-file-name "requests.log" dir))
          (romacs-browser-helper-program helper)
          (romacs-browser-cef-path '("/usr/lib/cef"))
          (romacs-browser-adblock-enabled t)
          (romacs-browser-adblock-lists nil)
          (romacs-browser-adblock-disabled-sites nil)
          (romacs-browser-adblock-cache-directory (expand-file-name "cache" dir))
          (romacs-browser-adblock--synced t))
     (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
     (unless helper (ert-skip "no browser helper (ROMACS_BROWSER_TEST_HELPER)"))
     (romacs-browser-shutdown)
     (let* ((srv (romacs-browser-adblock-tests--start-server log-file))
            (proc (car srv))
            (port (cdr srv)))
       (unwind-protect
           (progn ,@body)
         (ignore-errors (delete-process proc))
         (romacs-browser-shutdown)
         (romacs--browser-dispatch)
         (delete-directory dir t)))))

(ert-deftest romacs-browser-adblock-pure-helpers-and-binding ()
  "Host extraction, parent-site toggle, badge rendering, and C-c C-a binding work."
  (should (equal (romacs-browser-adblock--host "https://WWW.YouTube.com:443/watch?v=1")
                 "www.youtube.com"))
  (should (equal (romacs-browser-adblock--host "http://127.0.0.1:8080/page") "127.0.0.1"))
  (should-not (romacs-browser-adblock--host "about:blank"))
  (should-not (romacs-browser-adblock--host "file:///tmp/a.html"))
  (should (eq (lookup-key romacs-browser-mode-map (kbd "C-c C-a"))
              'romacs-browser-toggle-adblock))
  ;; Subdomain inherits parent disabled-site entry and toggle removes parent entry.
  (let ((romacs-browser-adblock-disabled-sites '("example.com" "other.org"))
        (reloaded nil)
        (synced nil))
    (should (romacs-browser-adblock--host-disabled-p "www.example.com"))
    (should (romacs-browser-adblock--host-disabled-p "a.b.example.com"))
    (should-not (romacs-browser-adblock--host-disabled-p "notexample.com"))
    (cl-letf (((symbol-function 'romacs-browser--page) (lambda () 1))
              ((symbol-function 'romacs-browser-page-state)
               (lambda (_p) '(:url "https://www.example.com/watch")))
              ((symbol-function 'romacs-browser-adblock--sync) (lambda (&optional _p) (setq synced t)))
              ((symbol-function 'romacs-browser--go) (lambda (_p how) (setq reloaded how))))
      (romacs-browser-toggle-adblock))
    (should synced)
    (should (eq reloaded 'reload))
    (should (equal romacs-browser-adblock-disabled-sites '("other.org"))))
  ;; Non-blocking update queues with :wait :false by default.
  (let (called-params)
    (cl-letf (((symbol-function 'romacs-browser-adblock--any-live-page) (lambda () 1))
              ((symbol-function 'romacs-browser-adblock--sync) #'ignore)
              ((symbol-function 'romacs-browser-call)
               (lambda (_p _m params _t) (setq called-params params) '(:updating t))))
      (romacs-browser-adblock-update))
    (should (equal called-params '(:wait :false))))
  (with-temp-buffer
    (setq-local romacs-browser-adblock--page-status '(:enabled t :siteDisabled nil :blocked 4))
    (let ((badge (romacs-browser-adblock--badge)))
      (should (equal (substring-no-properties badge) " Ad:4"))
      (should (eq (get-text-property 1 'face badge) 'romacs-browser-adblock-badge)))
    (setq-local romacs-browser-adblock--page-status '(:enabled t :siteDisabled t :blocked 0))
    (let ((badge (romacs-browser-adblock--badge)))
      (should (equal (substring-no-properties badge) " Ad:off"))
      (should (eq (get-text-property 1 'face badge) 'romacs-browser-adblock-off)))))

(ert-deftest romacs-browser-adblock-network-scriptlet-csp-and-trust-cef ()
  "Network blocking, main-world scriptlets, trusted permissions, and CSP-safe CSS work."
  (romacs-browser-adblock-tests--with-cef
    (let* ((res-file (expand-file-name "resources.json" dir))
           (res-json (json-serialize
                      (vector
                       (list :name "set-constant.js" :aliases []
                             :kind (list :mime "application/javascript")
                             :content (base64-encode-string "function setConstant(k, v) { self[k] = v; }" t)
                             :dependencies [] :permission 0)
                       (list :name "trusted-flag.js" :aliases []
                             :kind (list :mime "application/javascript")
                             :content (base64-encode-string "function trustedFlag(k, v) { self[k] = v; }" t)
                             :dependencies [] :permission 1))))
           (page (romacs-browser-open-page "about:blank")))
      (write-region res-json nil res-file nil 'silent)
      (romacs-browser-wait-load page 30)
      ;; Untrusted list cannot execute permission=1 scriptlet.
      (romacs-browser-call page "Romacs.adblock.configure"
                           (list :enabled t
                                 :cacheDir (expand-file-name "cache" dir)
                                 :resourcesPath res-file
                                 :rulesText (concat "||127.0.0.1^*/ad.js$script\n"
                                                    "127.0.0.1###ad-box\n"
                                                    "127.0.0.1##+js(set-constant, __adFlag, patched)\n"
                                                    "127.0.0.1##+js(trusted-flag, __trustedFlag, secret)\n"))
                           10)
      (romacs-browser-navigate page (format "http://127.0.0.1:%d/page" port))
      (romacs-browser-wait-load page 30)
      (let ((status (romacs-browser-call page "Romacs.adblock.status" (list :page page) 5))
            (logs (romacs-browser-adblock-tests--read-log log-file)))
        (should (> (plist-get status :blocked) 0))
        (should-not (member "127.0.0.1 /ad.js" logs))
        (should (member "127.0.0.1 /ok.js" logs))
        (should (eq (romacs-browser-adblock-tests--eval page "Boolean(window.__okLoaded)") t))
        (should-not (romacs-browser-adblock-tests--eval page "Boolean(window.__adLoaded)"))
        (should (equal (romacs-browser-adblock-tests--eval page "window.__seenMain") "patched"))
        (should (equal (romacs-browser-adblock-tests--eval page "window.__seenTrusted") "missing"))
        (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                       "none")))
      ;; Trusted list executes permission=1 scriptlet.
      (romacs-browser-call page "Romacs.adblock.configure"
                           (list :enabled t
                                 :cacheDir (expand-file-name "cache" dir)
                                 :resourcesPath res-file
                                 :trustedRulesText "127.0.0.1##+js(trusted-flag, __trustedFlag, secret)\n")
                           10)
      (romacs-browser--go page 'reload)
      (romacs-browser-wait-load page 30)
      (should (equal (romacs-browser-adblock-tests--eval page "window.__seenTrusted") "secret"))
      (romacs-browser-close-page page))))

(ert-deftest romacs-browser-adblock-subresource-redirect-keeps-site-policy-cef ()
  "A cross-host subresource redirect must not change the page's site policy."
  (romacs-browser-adblock-tests--with-cef
    (let ((page (romacs-browser-open-page "about:blank")))
      (romacs-browser-wait-load page 30)
      (romacs-browser-call page "Romacs.adblock.configure"
                           (list :enabled t
                                 :disabledSites ["localhost"]
                                 :cacheDir (expand-file-name "cache" dir)
                                 :rulesText "||127.0.0.1^*/ad.js$script\n127.0.0.1###ad-box\n")
                           10)
      (romacs-browser-navigate page (format "http://127.0.0.1:%d/sub-redir-page" port))
      (romacs-browser-wait-load page 30)
      (let ((status (romacs-browser-call page "Romacs.adblock.status" (list :page page) 5)))
        (should (eq (romacs-browser-adblock-tests--eval page "Boolean(window.__okLoaded)") t))
        (should-not (romacs-browser-adblock-tests--eval page "Boolean(window.__adLoaded)"))
        (should-not (plist-get status :siteDisabled))
        (should (> (plist-get status :blocked) 0))
        (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                       "none")))
      (romacs-browser-close-page page))))

(ert-deftest romacs-browser-adblock-navigation-redirect-and-history-cef ()
  "Cosmetics and scriptlets survive link click, cross-host redirect, and back/forward."
  (romacs-browser-adblock-tests--with-cef
    (let* ((res-file (expand-file-name "resources.json" dir))
           (res-json (json-serialize
                      (vector
                       (list :name "set-constant.js" :aliases []
                             :kind (list :mime "application/javascript")
                             :content (base64-encode-string "function setConstant(k, v) { self[k] = v; }" t)
                             :dependencies [] :permission 0))))
           (page (romacs-browser-open-page "about:blank")))
      (write-region res-json nil res-file nil 'silent)
      (romacs-browser-wait-load page 30)
      (romacs-browser-call page "Romacs.adblock.configure"
                           (list :enabled t
                                 :cacheDir (expand-file-name "cache" dir)
                                 :resourcesPath res-file
                                 :rulesText (concat "127.0.0.1###ad-box\n"
                                                    "127.0.0.1##+js(set-constant, __adFlag, on127)\n"
                                                    "localhost###local-ad\n"
                                                    "localhost##+js(set-constant, __localFlag, onLocal)\n"))
                           10)
      (romacs-browser-navigate page (format "http://127.0.0.1:%d/page" port))
      (romacs-browser-wait-load page 30)
      ;; Click link to /page2 (same host).
      (romacs-browser-adblock-tests--eval page "document.getElementById('next').click(); true")
      (let ((deadline (+ (float-time) 10.0)))
        (while (and (< (float-time) deadline)
                    (let ((st (romacs-browser-page-state page)))
                      (or (not (equal (plist-get st :title) "Page2"))
                          (plist-get st :loading))))
          (sleep-for 0.05)))
      (should (equal (romacs-browser-adblock-tests--eval page "window.__seenMain") "on127"))
      (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                     "none"))
      ;; Navigate to /page (real history entry), then cross-host redirect 127.0.0.1 -> localhost.
      (romacs-browser-navigate page (format "http://127.0.0.1:%d/page" port))
      (romacs-browser-wait-load page 30)
      (should (equal (romacs-browser-adblock-tests--eval page "window.__seenMain") "on127"))
      (romacs-browser-navigate page (format "http://127.0.0.1:%d/to-localhost" port))
      (romacs-browser-wait-load page 30)
      (should (equal (romacs-browser-adblock-tests--eval page "location.hostname") "localhost"))
      (should (equal (romacs-browser-adblock-tests--eval page "window.__seenLocal") "onLocal"))
      (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('local-ad')).display")
                     "none"))
      ;; Back to 127.0.0.1 and forward to localhost again.
      (romacs-browser--go page 'back)
      (romacs-browser-wait-load page 30)
      (should (equal (romacs-browser-adblock-tests--eval page "window.__seenMain") "on127"))
      (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                     "none"))
      (romacs-browser--go page 'forward)
      (romacs-browser-wait-load page 30)
      (should (equal (romacs-browser-adblock-tests--eval page "window.__seenLocal") "onLocal"))
      (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('local-ad')).display")
                     "none"))
      (romacs-browser-close-page page))))

(ert-deftest romacs-browser-adblock-toggle-command-and-file-refresh-cef ()
  "Toggle command disables/re-enables blocking on site, and file:// refresh hot-swaps rules."
  (romacs-browser-adblock-tests--with-cef
    (let* ((list-file (expand-file-name "filters.txt" dir))
           (list-url (concat "file://" list-file))
           (romacs-browser-adblock-lists (list list-url))
           (buf (romacs-browser-make-buffer "about:blank"))
           (page (buffer-local-value 'romacs-browser-page buf)))
      (unwind-protect
          (with-current-buffer buf
            (romacs-browser-wait-load page 30)
            (write-region "||127.0.0.1^*/ad.js$script\n127.0.0.1###ad-box\n" nil list-file nil 'silent)
            (romacs-browser-adblock--sync page)
            (romacs-browser-call page "Romacs.adblock.refresh" '(:wait t) 30)
            (romacs-browser-navigate page (format "http://127.0.0.1:%d/page" port))
            (romacs-browser-wait-load page 30)
            (romacs--browser-dispatch)
            (should-not (romacs-browser-adblock-tests--eval page "Boolean(window.__adLoaded)"))
            (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                           "none"))
            ;; Toggle off for 127.0.0.1: reloads with ad loaded and visible.
            (romacs-browser-toggle-adblock)
            (romacs-browser-wait-load page 30)
            (romacs--browser-dispatch)
            (should (member "127.0.0.1" romacs-browser-adblock-disabled-sites))
            (should (eq (romacs-browser-adblock-tests--eval page "Boolean(window.__adLoaded)") t))
            (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                           "block"))
            ;; Toggle back on: reloads with ad blocked and hidden.
            (romacs-browser-toggle-adblock)
            (romacs-browser-wait-load page 30)
            (romacs--browser-dispatch)
            (should-not (member "127.0.0.1" romacs-browser-adblock-disabled-sites))
            (should-not (romacs-browser-adblock-tests--eval page "Boolean(window.__adLoaded)"))
            (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                           "none"))
            ;; Hot-swap a newly added rule via file:// refresh with wait=true.
            (romacs-browser-navigate page (format "http://127.0.0.1:%d/refresh-page" port))
            (romacs-browser-wait-load page 30)
            (should (eq (romacs-browser-adblock-tests--eval page "Boolean(window.__ad2Loaded)") t))
            (write-region "||127.0.0.1^*/ad.js$script\n||127.0.0.1^*/ad2.js$script\n" nil list-file nil 'silent)
            (romacs-browser-call page "Romacs.adblock.refresh" '(:wait t) 30)
            (romacs-browser--go page 'reload)
            (romacs-browser-wait-load page 30)
            (should-not (romacs-browser-adblock-tests--eval page "Boolean(window.__ad2Loaded)")))
        (when (buffer-live-p buf) (kill-buffer buf))))))

(defun romacs-browser-adblock-tests--wait-until (pred &optional seconds)
  "Poll PRED until it returns non-nil or SECONDS (default 5) elapse."
  (let ((deadline (+ (float-time) (or seconds 5.0)))
        (val nil))
    (while (and (not (setq val (funcall pred))) (< (float-time) deadline))
      (sleep-for 0.02))
    val))

(ert-deftest romacs-browser-adblock-first-load-no-reload-cef ()
  "Opening a new page runs main-world scriptlets and cosmetic CSS on the first load without reload."
  (romacs-browser-adblock-tests--with-cef
    (let* ((res-file (expand-file-name "resources.json" dir))
           (res-json (json-serialize
                      (vector
                       (list :name "set-constant.js" :aliases []
                             :kind (list :mime "application/javascript")
                             :content (base64-encode-string "function setConstant(k, v) { self[k] = v; }" t)
                             :dependencies [] :permission 0))))
           (ctrl (romacs-browser-open-page "about:blank"))
           (target (format "http://127.0.0.1:%d/page" port)))
      (write-region res-json nil res-file nil 'silent)
      (romacs-browser-wait-load ctrl 30)
      (romacs-browser-call ctrl "Romacs.adblock.configure"
                           (list :enabled t
                                 :cacheDir (expand-file-name "cache" dir)
                                 :resourcesPath res-file
                                 :rulesText (concat "||127.0.0.1^*/ad.js$script\n"
                                                    "127.0.0.1###ad-box\n"
                                                    "127.0.0.1##+js(set-constant, __adFlag, firstload)\n"))
                           10)
      (dotimes (_ 20)
        (let* ((p (romacs-browser-open-page target))
               (st (romacs-browser-wait-load p 30)))
          (unwind-protect
              (progn
                (should (equal (plist-get st :url) target))
                (should-not (plist-get st :can-go-back))
                (let ((hist (romacs-browser-call p "Page.getNavigationHistory" nil 5)))
                  (should (= (plist-get hist :currentIndex) 0))
                  (should (= (length (plist-get hist :entries)) 1)))
                (should-not (romacs-browser-adblock-tests--eval p "Boolean(window.__adLoaded)"))
                (should (equal (romacs-browser-adblock-tests--eval p "window.__seenMain") "firstload"))
                (should (equal (romacs-browser-adblock-tests--eval p "getComputedStyle(document.getElementById('ad-box')).display")
                               "none"))
                (should (= (romacs-browser-adblock-tests--eval p "document.adoptedStyleSheets.length") 1)))
            (romacs-browser-close-page p))))
      (romacs-browser-close-page ctrl))))

(ert-deftest romacs-browser-adblock-cold-refresh-live-css-cef ()
  "Cold-cache background refresh live-injects cosmetic CSS without reloading or duplicating sheets."
  (romacs-browser-adblock-tests--with-cef
    (let* ((list-file (expand-file-name "live.txt" dir))
           (list-url (concat "file://" list-file))
           (page (romacs-browser-open-page (format "http://127.0.0.1:%d/page" port))))
      (unwind-protect
          (progn
            (romacs-browser-wait-load page 30)
            (should (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                           "block"))
            (should (= (romacs-browser-adblock-tests--eval page "document.adoptedStyleSheets.length") 0))
            (write-region "127.0.0.1###ad-box\n" nil list-file nil 'silent)
            (romacs-browser-call page "Romacs.adblock.configure"
                                 (list :enabled t
                                       :cacheDir (expand-file-name "cache" dir)
                                       :lists (vector list-url)
                                       :refreshSeconds 0)
                                 10)
            (romacs-browser-call page "Romacs.adblock.refresh" '(:wait t) 30)
            (should (romacs-browser-adblock-tests--wait-until
                     (lambda ()
                       (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                              "none"))))
            (should (= (romacs-browser-adblock-tests--eval page "document.adoptedStyleSheets.length") 1))
            ;; Second refresh updates the existing sheet in place without stacking duplicates.
            (write-region "127.0.0.1###ad-box\n127.0.0.1##.extra-ad\n" nil list-file nil 'silent)
            (romacs-browser-call page "Romacs.adblock.refresh" '(:wait t) 30)
            (should (romacs-browser-adblock-tests--wait-until
                     (lambda ()
                       (and (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                                   "none")
                            (= (romacs-browser-adblock-tests--eval page "document.adoptedStyleSheets.length") 1)))))
            ;; Removing the last cosmetic rule clears the live sheet immediately without reload.
            (write-region "" nil list-file nil 'silent)
            (romacs-browser-call page "Romacs.adblock.refresh" '(:wait t) 30)
            (should (romacs-browser-adblock-tests--wait-until
                     (lambda ()
                       (and (equal (romacs-browser-adblock-tests--eval page "getComputedStyle(document.getElementById('ad-box')).display")
                                   "block")
                            (= (romacs-browser-adblock-tests--eval page "document.adoptedStyleSheets.length") 0))))))
        (romacs-browser-close-page page)))))

(provide 'romacs-browser-adblock-tests)
;;; romacs-browser-adblock-tests.el ends here
