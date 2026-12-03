;;; agent-history-page.el --- scaling probe  -*- lexical-binding: t -*-

;; A delegated session's log: one prompt, then N lines of about 1 KiB,
;; each going on from the one before, viewed and paged up once: 4 MB and
;; 32 MB.  The view reads the page at the log's end and the one above it,
;; whatever the log's length: a slope of 20 instructions a line leaves
;; room for the run-to-run noise (under 15) and none for the log read, not
;; even scanned for its newlines.
(scaling-probe agent-history-page :n 4096 :k 8 :slope 20
  :setup (let ((file (make-temp-file "scaling-delegated-" nil ".jsonl"))
               (words (mapconcat #'identity (make-list 200 "word") " ")))
           (scaling--agent)
           (require 'romacs-agent-history)
           (with-temp-file file
             (insert "{\"type\":\"user\",\"uuid\":\"u0\",\"parentUuid\":null,\"cwd\":\"/tmp\",\"message\":{\"role\":\"user\",\"content\":\"the brief\"}}\n")
             (dotimes (i n)
               (insert (format "{\"type\":\"assistant\",\"uuid\":\"u%d\",\"parentUuid\":\"u%d\",\"message\":{\"id\":\"m%d\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"%d %s\"}]}}\n"
                               (1+ i) i (1+ i) i words))))
           (list :path file :id "scaling-page" :harness 'claude :provider "claude" :cwd "/tmp" :title "page"))
  :body (let ((buffer (romacs-agent-history-open it)))
          (with-current-buffer buffer (romacs-agent-log-earlier))
          (kill-buffer buffer)))
