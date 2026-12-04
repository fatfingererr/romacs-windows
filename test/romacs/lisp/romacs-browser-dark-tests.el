;;; romacs-browser-dark-tests.el --- Native CDP dark mode tests  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; Pure unit tests for effective dark-mode resolution, hooks, and bindings
;; plus real-CEF tests verifying `prefers-color-scheme' media queries and
;; `Emulation.setAutoDarkModeOverride' rendered pixel luminance.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-browser-mode)

(defun romacs-browser-dark-tests--cef-helper ()
  "Return the real `romacs-browser' helper path if present, else nil."
  (let* ((named (getenv "ROMACS_BROWSER_TEST_HELPER"))
         (helper (if (member named '(nil ""))
                     (expand-file-name "romacs-browser" invocation-directory)
                   named)))
    (and (file-regular-p helper) (file-executable-p helper) helper)))

(defun romacs-browser-dark-tests--eval (page expr)
  "Evaluate JavaScript EXPR in PAGE and return its value."
  (plist-get (plist-get (romacs-browser-call page "Runtime.evaluate"
                                             (list :expression expr :returnByValue t) 10)
                        :result)
             :value))

(defun romacs-browser-dark-tests--prefers-dark (page)
  "Return non-nil if PAGE matches `(prefers-color-scheme: dark)'."
  (eq (romacs-browser-dark-tests--eval
       page "window.matchMedia('(prefers-color-scheme: dark)').matches")
      t))

(defun romacs-browser-dark-tests--png-mean-luma (png-file)
  "Decode PNG-FILE using stdlib Python and return mean luminance (0..255)."
  (let* ((script
          "import struct, sys, zlib
data = open(sys.argv[1], 'rb').read()
assert data[:8] == b'\\x89PNG\\r\\n\\x1a\\n'
pos, w, h, ct, idat = 8, 0, 0, 0, bytearray()
while pos < len(data):
    n = struct.unpack('>I', data[pos:pos+4])[0]
    kind = data[pos+4:pos+8]
    body = data[pos+8:pos+8+n]
    pos += 12 + n
    if kind == b'IHDR':
        w, h, bd, ct = struct.unpack('>IIBB', body[:10])
    elif kind == b'IDAT':
        idat.extend(body)
    elif kind == b'IEND':
        break
bpp = 4 if ct == 6 else 3
raw = zlib.decompress(bytes(idat))
stride = w * bpp
prev = bytearray(stride)
total, count = 0.0, 0
for y in range(h):
    ft = raw[y * (stride + 1)]
    row = bytearray(raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
    for i in range(stride):
        a = row[i - bpp] if i >= bpp else 0
        b = prev[i]
        c = prev[i - bpp] if i >= bpp else 0
        if ft == 1: row[i] = (row[i] + a) & 255
        elif ft == 2: row[i] = (row[i] + b) & 255
        elif ft == 3: row[i] = (row[i] + ((a + b) >> 1)) & 255
        elif ft == 4:
            p = a + b - c
            pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
            pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
            row[i] = (row[i] + pr) & 255
    prev = row
    if y % 8 == 0:
        for x in range(0, w, 8):
            o = x * bpp
            total += 0.2126 * row[o] + 0.7152 * row[o + 1] + 0.0722 * row[o + 2]
            count += 1
print(f'{total / max(count, 1):.2f}')")
         (out (with-output-to-string
                (with-current-buffer standard-output
                  (unless (zerop (call-process "python3" nil t nil "-c" script png-file))
                    (error "Failed to decode PNG %s" png-file))))))
    (string-to-number (string-trim out))))

(defun romacs-browser-dark-tests--capture-luma (page dir name)
  "Capture a screenshot of PAGE into DIR/NAME and return its mean luminance."
  (let* ((res (romacs-browser-call page "Page.captureScreenshot" '(:format "png") 15))
         (b64 (plist-get res :data))
         (file (expand-file-name name dir)))
    (should (stringp b64))
    (let ((coding-system-for-write 'binary))
      (write-region (base64-decode-string b64) nil file nil 'silent))
    (romacs-browser-dark-tests--png-mean-luma file)))

(defmacro romacs-browser-dark-tests--with-cef (&rest body)
  "Run BODY with a fresh real-CEF helper and temp directory `dir'."
  (declare (indent 0))
  `(let* ((helper (romacs-browser-dark-tests--cef-helper))
          (dir (make-temp-file "romacs-dark-test" t))
          (romacs-browser-helper-program helper)
          (romacs-browser-cef-path '("/usr/lib/cef"))
          (romacs-browser-adblock-lists nil)
          (romacs-browser-adblock--synced t)
          (romacs-browser-dark-mode 'theme))
     (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
     (unless helper (ert-skip "no browser helper (ROMACS_BROWSER_TEST_HELPER)"))
     (romacs-browser-shutdown)
     (unwind-protect
         (progn ,@body)
       (romacs-browser-shutdown)
       (romacs--browser-dispatch)
       (delete-directory dir t))))

(ert-deftest romacs-browser-dark-pure-logic-and-binding ()
  "Effective dark-mode resolution, theme hook, and C-c C-d binding work."
  (should (eq (lookup-key romacs-browser-mode-map (kbd "C-c C-d"))
              'romacs-browser-toggle-dark-mode))
  (should (memq #'romacs-browser-dark--on-theme enable-theme-functions))
  (with-temp-buffer
    (let ((romacs-browser-dark-mode t))
      (should (romacs-browser-dark--effective-p)))
    (let ((romacs-browser-dark-mode nil))
      (should-not (romacs-browser-dark--effective-p)))
    (let ((romacs-browser-dark-mode 'theme))
      (cl-letf (((symbol-function 'frame-parameter) (lambda (_f _p) 'dark)))
        (should (romacs-browser-dark--effective-p))
        (setq-local romacs-browser--dark-mode-override 'light)
        (should-not (romacs-browser-dark--effective-p)))
      (setq-local romacs-browser--dark-mode-override nil)
      (cl-letf (((symbol-function 'frame-parameter) (lambda (_f _p) 'light)))
        (should-not (romacs-browser-dark--effective-p))
        (setq-local romacs-browser--dark-mode-override 'dark)
        (should (romacs-browser-dark--effective-p)))))
  ;; Global prefix toggle flips global option regardless of opposite buffer override.
  (with-temp-buffer
    (let ((romacs-browser-dark-mode t)
          (last-msg nil))
      (setq-local romacs-browser--dark-mode-override 'light)
      (cl-letf (((symbol-function 'romacs-browser--page) (lambda () 1))
                ((symbol-function 'romacs-browser-dark--apply-all) #'ignore)
                ((symbol-function 'message) (lambda (_fmt text) (setq last-msg text))))
        (romacs-browser-toggle-dark-mode '(4)))
      (should-not romacs-browser-dark-mode)
      (should-not romacs-browser--dark-mode-override)
      (should (eq (get-text-property 0 'face last-msg) 'romacs-browser-dark-badge)))))

(ert-deftest romacs-browser-dark-media-query-toggle-and-customize-cef ()
  "CDP prefers-color-scheme follows open, toggle, navigation, and defcustom."
  (romacs-browser-dark-tests--with-cef
    (let* ((f1 (expand-file-name "one.html" dir))
           (f2 (expand-file-name "two.html" dir))
           (u1 (concat "file://" f1))
           (u2 (concat "file://" f2))
           (romacs-browser-dark-mode t))
      (write-region "<!doctype html><title>One</title><p>One</p>" nil f1 nil 'silent)
      (write-region "<!doctype html><title>Two</title><p>Two</p>" nil f2 nil 'silent)
      (let* ((buf (romacs-browser-make-buffer u1))
             (page (buffer-local-value 'romacs-browser-page buf)))
        (unwind-protect
            (with-current-buffer buf
              (romacs-browser-wait-load page 30)
              (romacs--browser-dispatch)
              (should (romacs-browser-dark-tests--prefers-dark page))
              ;; Buffer-local toggle off -> light.
              (romacs-browser-toggle-dark-mode)
              (should-not (romacs-browser-dark-tests--prefers-dark page))
              ;; Survives navigation to a new document.
              (romacs-browser-navigate page u2)
              (romacs-browser-wait-load page 30)
              (romacs--browser-dispatch)
              (should-not (romacs-browser-dark-tests--prefers-dark page))
              ;; Buffer-local toggle back on -> dark.
              (romacs-browser-toggle-dark-mode)
              (should (romacs-browser-dark-tests--prefers-dark page))
              ;; Global toggle (prefix arg) switches off globally and clears override.
              (romacs-browser-toggle-dark-mode '(4))
              (should-not romacs-browser-dark-mode)
              (should-not (romacs-browser-dark-tests--prefers-dark page))
              ;; Customize setter updates live buffer immediately.
              (customize-set-variable 'romacs-browser-dark-mode t)
              (should (romacs-browser-dark-tests--prefers-dark page))
              (cl-letf (((symbol-function 'frame-parameter) (lambda (_f _p) 'light)))
                (customize-set-variable 'romacs-browser-dark-mode 'theme)
                (should-not (romacs-browser-dark-tests--prefers-dark page)))
              (cl-letf (((symbol-function 'frame-parameter) (lambda (_f _p) 'dark)))
                (romacs-browser-dark--on-theme 'modus-vivendi)
                (should (romacs-browser-dark-tests--prefers-dark page))))
          (when (buffer-live-p buf) (kill-buffer buf)))))))

(ert-deftest romacs-browser-dark-auto-dark-pixel-luminance-cef ()
  "Emulation.setAutoDarkModeOverride visibly darkens a plain white page."
  (romacs-browser-dark-tests--with-cef
    (let* ((file (expand-file-name "white.html" dir))
           (url (concat "file://" file))
           (romacs-browser-dark-mode nil))
      (write-region
       "<!doctype html><html><head><title>White</title><style>html,body{margin:0;width:100%;height:100%;background:#ffffff;color:#000000;}</style></head><body><h1>Bright White Page</h1></body></html>"
       nil file nil 'silent)
      (let* ((buf (romacs-browser-make-buffer url))
             (page (buffer-local-value 'romacs-browser-page buf)))
        (unwind-protect
            (with-current-buffer buf
              (romacs-browser-wait-load page 30)
              (romacs--browser-dispatch)
              (let ((light-luma (romacs-browser-dark-tests--capture-luma page dir "light.png")))
                (should (> light-luma 200.0))
                (romacs-browser-toggle-dark-mode)
                (sleep-for 0.1)
                (let ((dark-luma (romacs-browser-dark-tests--capture-luma page dir "dark.png")))
                  (should (< dark-luma 80.0))
                  (should (> (- light-luma dark-luma) 150.0)))))
          (when (buffer-live-p buf) (kill-buffer buf)))))))

(provide 'romacs-browser-dark-tests)
;;; romacs-browser-dark-tests.el ends here
