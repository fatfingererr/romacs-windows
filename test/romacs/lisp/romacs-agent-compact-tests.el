;;; romacs-agent-compact-tests.el --- Compaction and thinking in the transcript -*- lexical-binding: t; -*-
(require 'ert)
(require 'romacs-mcp)
(require 'romacs-test-socket)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-history))

(defconst romacs-agent-compact-tests--summary "This session continues: **Kept** facts.")

(defun romacs-agent-compact-tests--lines ()
  "A /compact's stream, as Claude Code writes it."
  (mapcar
   #'json-parse-string
   (list "{\"type\":\"system\",\"subtype\":\"status\",\"status\":\"compacting\"}"
         "{\"type\":\"system\",\"subtype\":\"status\",\"status\":null,\"compact_result\":\"success\"}"
         "{\"type\":\"system\",\"subtype\":\"compact_boundary\",\"compact_metadata\":{\"trigger\":\"manual\"}}"
         (format "{\"type\":\"user\",\"isSynthetic\":true,\"parent_tool_use_id\":null,\"message\":{\"role\":\"user\",\"content\":\"%s\"}}"
                 romacs-agent-compact-tests--summary)
         "{\"type\":\"user\",\"isReplay\":true,\"parent_tool_use_id\":null,\"message\":{\"role\":\"user\",\"content\":\"<local-command-stdout>Compacted </local-command-stdout>\"}}")))

(defun romacs-agent-compact-tests--events (session lines)
  "Fold LINES and return the public events seen by SESSION's observers."
  (let* ((events nil)
         (romacs-agent-event-functions
          (list (lambda (_ event) (push (romacs-agent--without event '(:seq :last :time)) events)))))
    (dolist (line lines)
      (romacs-agent--record session (romacs-mcp--object "seq" (1+ (romacs-agent-seq session)) "out" line)))
    (nreverse events)))

(defmacro romacs-agent-compact-tests--with-chat (var &rest body)
  (declare (indent 1))
  `(let ((,var (romacs-agent--make :id "c" :harness 'claude :state 'running :title "t"
                                   :tools (make-hash-table :test #'equal))))
     (with-temp-buffer
       (romacs-agent-chat-mode)
       (setq romacs-agent-ui--session ,var)
       ,@body)))

(defun romacs-agent-compact-tests--draw (session &rest event)
  (romacs-agent-ui--draw session event (current-buffer)))

(ert-deftest romacs-agent-compaction-is-one-event ()
  (let ((session (romacs-agent--make :harness 'claude)))
    (should (equal (romacs-agent-compact-tests--events session (romacs-agent-compact-tests--lines))
                   `((:type status :text "compacting")
                     (:type compacted :text ,romacs-agent-compact-tests--summary))))
    (should-not (romacs-agent-compacting session))))

(ert-deftest romacs-agent-failed-compaction-is-an-error ()
  (should (equal (romacs-agent--claude-status
                  (json-parse-string "{\"status\":null,\"compact_result\":\"failed\",\"compact_error\":\"too short\"}"))
                 '((:type error :text "Compaction failed: too short")))))

(ert-deftest romacs-agent-local-command-output-loses-its-tags ()
  (let ((session (romacs-agent--make :harness 'claude)))
    (should (equal (romacs-agent--claude-injected "<local-command-stdout>Total cost: $1</local-command-stdout>" nil)
                   '((:type status :text "Total cost: $1" :parent nil))))))

(ert-deftest romacs-agent-automatic-compaction-summary-is-blocks ()
  (let ((session (romacs-agent--make :harness 'claude)))
    (should (equal (romacs-agent-compact-tests--events
                    session (list (nth 2 (romacs-agent-compact-tests--lines))
                                  (json-parse-string
                                   "{\"type\":\"user\",\"isSynthetic\":true,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Kept.\"}]}}")))
                   '((:type compacted :text "Kept."))))))

(ert-deftest romacs-agent-cut-short-compaction-claims-no-later-line ()
  (let ((session (romacs-agent--make :harness 'claude))
        (lines (romacs-agent-compact-tests--lines)))
    (romacs-agent--decode-driver-record session 'out (nth 2 lines))
    (should-not (romacs-agent-compacting session))
    (romacs-agent-compact-tests--events session (list (nth 2 lines)))
    (should (romacs-agent-compacting session))
    (should-not (cl-find 'compacted
                         (romacs-agent-compact-tests--events
                          session (list (json-parse-string "{\"type\":\"system\",\"subtype\":\"hook\"}") (nth 3 lines)))
                         :key (lambda (event) (plist-get event :type))))))

(ert-deftest romacs-agent-sweep-keeps-a-route-that-answers ()
  (let* ((root (romacs-test-socket-directory "rs")) (routes (expand-file-name "route/" root)) (editors (expand-file-name "editor/" root))
         (live (expand-file-name (concat "1" romacs-mcp-endpoint-suffix) editors)) (server nil)
         ;; A route is a link, and a file on Windows.
         (file-p (romacs-agent--route-file "")) (suffix (if file-p ".route" ".sock"))
         (lead (lambda (endpoint route)
                 (if file-p (write-region (concat (file-name-nondirectory endpoint) "\n") nil route nil 'silent) (make-symbolic-link endpoint route))))
         (answering (expand-file-name (concat "a" suffix) routes)) (dead (expand-file-name (concat "d" suffix) routes)))
    (unwind-protect
        (progn
          (dolist (dir (list routes editors)) (make-directory dir) (set-file-modes dir #o700))
          (setq server (make-network-process :name "sweep-test" :family (romacs-mcp-endpoint-family live) :service live :server t :noquery t))
          (funcall lead live answering)
          (funcall lead (expand-file-name (concat "2" romacs-mcp-endpoint-suffix) editors) dead)
          (cl-letf (((symbol-function 'romacs-agent--runtime-root) (lambda () root))
                    ((symbol-function 'romacs-agent--state-root) (lambda () (expand-file-name "state/" root)))
                    ((symbol-function 'romacs-agent--sessions-base) (lambda () (expand-file-name "none/" root))))
            (romacs-agent--sweep))
          (should (file-attributes answering))
          (should-not (file-attributes dead)))
      (when server (delete-process server))
      (delete-directory root t))))

(ert-deftest romacs-agent-history-keeps-the-compaction ()
  (let ((events (funcall (romacs-agent-history--get 'claude :events)
                 (list (json-parse-string
                        (format "{\"type\":\"user\",\"isCompactSummary\":true,\"message\":{\"content\":\"%s\"}}"
                                romacs-agent-compact-tests--summary))))))
    (should (equal events `((:type compacted :text ,romacs-agent-compact-tests--summary))))))

(ert-deftest romacs-agent-claude-asks-for-thinking-text ()
  (cl-letf (((symbol-function 'romacs-agent--write-json) #'ignore))
    (let ((argv (romacs-agent--claude-argv (romacs-agent--make :id "c" :harness 'claude) nil)))
      (should (equal (cadr (member "--thinking-display" argv)) "summarized")))))

(ert-deftest romacs-agent-unstreamed-thinking-is-shown ()
  (let* ((session (romacs-agent--make :harness 'claude :tools (make-hash-table :test #'equal)))
         (line (json-parse-string "{\"type\":\"assistant\",\"parent_tool_use_id\":null,\"message\":{\"id\":\"m\",\"content\":[{\"type\":\"thinking\",\"thinking\":\"Weigh it.\"}]}}")))
    (should (equal (romacs-agent--decode-driver-record session 'out line)
                   '((:type thinking :text "Weigh it." :parent nil))))
    (puthash "m" t (romacs-agent-streamed session))
    (should-not (romacs-agent--decode-driver-record session 'out line))))
