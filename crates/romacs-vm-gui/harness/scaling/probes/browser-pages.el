;;; browser-pages.el --- scaling probe  -*- lexical-binding: t -*-

;; N browser pages open on the stand-in helper (no CEF), loaded and
;; quiet, each owned by one buffer.  The body works one page: twenty
;; DevTools calls, two navigations each waited for and its events
;; dispatched, then three hundred idle rounds with no event pending.
;; Each request reaches its page by id and each round asks one flag, so
;; N costs nothing.  Measured, ten runs: a slope of -0.1 to 9
;; instructions a page, once 122 under a load of 60, where the waits
;; woke more often (a wake is the reader's timing, not N).  The budget of
;; 200 holds that and no pass over the pages: a pass in each idle round
;; adds at least 300 a page, one in each call 20 times its cost a page.
;; Only the evaluating thread is counted: the reader thread's work per
;; push is its own.
(scaling-probe browser-pages :n 200 :slope 200
  :setup (let* ((root (expand-file-name "../../../../.." scaling--probe-directory))
                (dir (make-temp-file "scaling-browser" t))
                (page-url (lambda (name)
                            (let ((file (expand-file-name name dir)))
                              (write-region (format "<title>%s</title>" name) nil file nil 'silent)
                              (concat "file://" file))))
                (buffer (get-buffer-create " *scaling-pages*")))
           (require 'romacs-browser)
           (dolist (file '("libcef.so" "icudtl.dat"))
             (write-region "" nil (expand-file-name file dir) nil 'silent))
           (setq romacs-browser-helper-program
                 (expand-file-name "test/romacs/lisp/romacs-browser-resources/stub-helper.py" root)
                 romacs-browser-cef-path (list dir))
           (let* ((url (funcall page-url "a.html"))
                  (pages (cl-loop repeat n collect (romacs-browser-open-page url buffer)))
                  (work (list (car pages) (funcall page-url "b.html") (funcall page-url "c.html"))))
             (romacs-browser-wait-load (car (last pages)) 30)
             (romacs--browser-dispatch)
             ;; One round of the body's work on another page: what a first
             ;; round pays once is not counted as the body's.
             (romacs-browser-call (cadr pages) "Runtime.evaluate" '(:expression "1+1") 10)
             (romacs-browser-navigate (cadr pages) (nth 1 work))
             (romacs-browser-wait-load (cadr pages) 10)
             (romacs--browser-dispatch)
             (romacs--idle-round nil)
             work))
  :body (pcase-let ((`(,page . ,urls) it))
          (dotimes (_ 20)
            (unless (equal (plist-get (plist-get (romacs-browser-call page "Runtime.evaluate" '(:expression "1+1") 10) :result) :value) 2)
              (error "The stand-in helper did not answer 1+1")))
          (dolist (url urls)
            (romacs-browser-navigate page url)
            (unless (equal (plist-get (romacs-browser-wait-load page 10) :url) url)
              (error "The navigation did not load"))
            (unless (romacs--browser-dispatch) (error "No page event to dispatch")))
          (dotimes (_ 300) (romacs--idle-round nil))))
