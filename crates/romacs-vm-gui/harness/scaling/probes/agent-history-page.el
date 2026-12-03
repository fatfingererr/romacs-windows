;;; agent-history-page.el --- scaling probe  -*- lexical-binding: t -*-

;; A delegated session's log: one prompt, then N-1 records of exactly
;; 1 KiB each (4 MiB at N=4096, 384 MiB at K*N=393216), viewed and paged
;; up once.  Opening and one page-up must read the exact same byte count
;; at both sizes (:bytes t), and the instruction slope over 389,120 added
;; records clears run-to-run noise well below 20 instructions a record.
(scaling-probe agent-history-page :n 4096 :k 96 :slope 20 :bytes t
  :setup (let* ((file (make-temp-file "scaling-delegated-" nil ".jsonl"))
                (tail 256)
                (prefix (- n tail 1))
                (pad-to (lambda (head tail-s)
                          (concat head (make-string (- 1024 (length head) (length tail-s)) ?a) tail-s)))
                (prompt (funcall pad-to
                                 "{\"type\":\"user\",\"uuid\":\"u0\",\"parentUuid\":null,\"cwd\":\"/tmp\",\"message\":{\"role\":\"user\",\"content\":\""
                                 "\"}}\n"))
                (filler (funcall pad-to
                                 "{\"type\":\"assistant\",\"uuid\":\"uf\",\"parentUuid\":\"u0\",\"message\":{\"id\":\"mf\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\""
                                 "\"}]}}\n"))
                (chunk (apply #'concat (make-list 1024 filler))))
           (scaling--agent)
           (require 'romacs-agent-history)
           (let ((coding-system-for-write 'no-conversion))
             (write-region prompt nil file nil 'silent)
             (let ((left prefix))
               (while (>= left 1024)
                 (write-region chunk nil file t 'silent)
                 (setq left (- left 1024)))
               (when (> left 0)
                 (write-region (apply #'concat (make-list left filler)) nil file t 'silent)))
             (let ((lines nil))
               (dotimes (i tail)
                 (let ((id (1+ i)) (prev (if (= i 0) "uf" (format "ut%d" i))))
                   (push (funcall pad-to
                                  (format "{\"type\":\"assistant\",\"uuid\":\"ut%d\",\"parentUuid\":\"%s\",\"message\":{\"id\":\"mt%d\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"%d "
                                          id prev id i)
                                  "\"}]}}\n")
                         lines)))
               (write-region (apply #'concat (nreverse lines)) nil file t 'silent)))
           (list :path file :id "scaling-page" :harness 'claude :provider "claude" :cwd "/tmp" :title "page"))
  :body (let ((fill (symbol-function 'romacs--harness-log-fill)))
          (cl-letf (((symbol-function 'romacs--harness-log-fill)
                     (lambda (&rest args)
                       (let ((page (apply fill args)))
                         (scaling-bytes-add (plist-get page :scanned))
                         page))))
            (let ((buffer (romacs-agent-history-open it)))
              (with-current-buffer buffer (romacs-agent-log-earlier))
              (kill-buffer buffer))))
  :cleanup (when-let* ((file (plist-get it :path)))
             (when (file-exists-p file) (delete-file file))))
