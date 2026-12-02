;;; perfbench-headline-stream.el --- visible chat streaming workloads  -*- lexical-binding: t -*-

(defconst perfbench-headline-stream--prompt "What happened in the last build?")
(defconst perfbench-headline-stream--draft "Please follow up on the last change and summarize the remaining work.")
(defconst perfbench-headline-stream--seed "The remaining **checks** are running.")
(defconst perfbench-headline-stream--chunk
  (let ((text "\n\nThe last **check** passed. Next I will inspect the remaining cases and report them."))
    (concat text (make-string (- 100 (string-bytes text)) ?x))))

(defconst perfbench-headline-stream--history
  (let* ((line "The current test passes with the default flags. The next pass checks the saved state.\n")
         (paragraph (concat line line line line "\n"))
         (page (concat "## Build and test notes\n\nThe **editor** completed the previous run.\n\n"
                       (apply #'concat (make-list 11 paragraph)))))
    (apply #'concat (make-list 16 page))))

(defvar perfbench-headline-stream--romacs nil)
(defvar perfbench-headline-stream--chats nil "List of (BUFFER . STREAM) pairs shown in the frame.")
(defvar perfbench-headline-stream--times nil)
(defvar perfbench-headline-stream--steps nil)
(defvar perfbench-headline-stream--gap nil)
(defvar perfbench-headline-stream--bytes nil)

(defun perfbench-headline-stream-init (romacs packages)
  "Load the editor's real chat implementation.  GNU loads PACKAGES privately."
  (setq perfbench-headline-stream--romacs romacs)
  (if romacs
      (require 'romacs-agent)
    (dolist (path packages) (add-to-list 'load-path path))
    (require 'markdown-mode)
    (require 'gptel))
  t)

(defun perfbench-headline-stream--history (size draw)
  "Send SIZE ASCII bytes of shared history to DRAW, one response at a time."
  (let ((left size)
        (length (length perfbench-headline-stream--history)))
    (while (> left 0)
      (let ((bytes (min length left)))
        (funcall draw (substring perfbench-headline-stream--history 0 bytes))
        (setq left (- left bytes))))))

(defun perfbench-headline-stream--event (session type &optional text)
  (romacs-agent-log--on-event session (list :type type :text text)))

(defun perfbench-headline-stream--romacs-chat (size id)
  (let* ((name (format "Perfbench chat %d" id))
         (session (romacs-agent--make :id (format "perfbench-chat-%d" id) :harness 'claude :title name
                                     :dir temporary-file-directory))
         (buffer (romacs-agent-log-chat session)))
    (perfbench-headline-stream--history
     size (lambda (response)
            (perfbench-headline-stream--event session 'input perfbench-headline-stream--prompt)
            (perfbench-headline-stream--event session 'delta response)
            (perfbench-headline-stream--event session 'message-end)))
    (perfbench-headline-stream--event session 'delta perfbench-headline-stream--seed)
    (with-current-buffer buffer
      (goto-char (point-max))
      (insert perfbench-headline-stream--draft))
    (cons buffer session)))

(defun perfbench-headline-stream--gptel-start (response)
  "Insert RESPONSE as the start of a streamed gptel reply."
  (let ((info (list :position (point-marker) :tracking-marker nil)))
    (gptel-curl--stream-insert-response response info)
    (goto-char (point-max))
    info))

(defun perfbench-headline-stream--gnu-chat (size id)
  (with-current-buffer (generate-new-buffer (format "*Perfbench gptel %d*" id))
    (markdown-mode)
    (gptel-mode 1)
    (perfbench-headline-stream--history
     size (lambda (response)
            (insert "\n\n" (gptel-prompt-prefix-string) perfbench-headline-stream--prompt)
            (perfbench-headline-stream--gptel-start response)))
    (let* ((info (perfbench-headline-stream--gptel-start (copy-sequence perfbench-headline-stream--seed)))
           (tail (plist-get info :tracking-marker)))
      (set-marker-insertion-type tail nil)
      (insert "\n\n" (gptel-prompt-prefix-string) perfbench-headline-stream--draft)
      (set-marker-insertion-type tail t)
      (cons (current-buffer) info))))

(defun perfbench-headline-stream--show (chat window)
  (set-window-buffer window (car chat))
  (with-selected-window window
    (goto-char (point-max))
    (recenter -1)
    (when perfbench-headline-stream--romacs
      (romacs-agent-log-faces--batch (current-buffer))
      (when romacs-agent-log-faces--failed (error "%s" romacs-agent-log-faces--failed))
      (romacs-markdown--block-at (marker-position (romacs-agent-log-stream-at romacs-agent-log--stream))))))

(defun perfbench-headline-stream--visible-p (chat)
  "Whether the stream end in CHAT is visible in its window."
  (with-current-buffer (car chat)
    (let ((window (get-buffer-window))
          (at (if perfbench-headline-stream--romacs
                  (romacs-agent-log-stream-at romacs-agent-log--stream)
                (plist-get (cdr chat) :tracking-marker))))
      (and window (pos-visible-in-window-p at window t)))))

(defun perfbench-headline-stream--append (chat)
  "Deliver one real 100-byte delta and let both visible chats redisplay."
  (with-current-buffer (car chat)
    (let ((before (position-bytes (point-max)))
          (chunk (copy-sequence perfbench-headline-stream--chunk)))
      (if perfbench-headline-stream--romacs
          (perfbench-headline-stream--event (cdr chat) 'delta chunk)
        (gptel-curl--stream-insert-response chunk (cdr chat)))
      (redisplay t)
      (when (and perfbench-headline-stream--romacs romacs-agent-log-faces--failed)
        (error "%s" romacs-agent-log-faces--failed))
      (unless (= 100 (- (position-bytes (point-max)) before))
        (error "The visible chat did not gain 100 bytes")))))

(defun perfbench-headline-stream--step (index)
  "Deliver the next chunk in round-robin order."
  (condition-case err
      (let* ((chats (length perfbench-headline-stream--chats))
             (start (float-time)))
        (perfbench-headline-stream--append (nth (% index chats) perfbench-headline-stream--chats))
        (push (- (float-time) start) perfbench-headline-stream--times)
        (if (= (1+ index) (* chats perfbench-headline-stream--steps))
            (perfbench-headline-gui--finish (1+ index) nil)
          (run-at-time perfbench-headline-stream--gap nil #'perfbench-headline-stream--step (1+ index))))
    (error (perfbench-headline-gui--finish nil (error-message-string err)))))

(defun perfbench-headline-stream--run ()
  (interactive)
  (perfbench-headline-gui--begin)
  (perfbench-headline-stream--step 0))

(defun perfbench-headline-stream-arm (size chats steps gap done)
  "Prepare CHATS visible buffers with SIZE history bytes and STEPS deltas each, GAP seconds apart."
  (delete-other-windows)
  (dolist (chat perfbench-headline-stream--chats) (kill-buffer (car chat)))
  (let* ((make-chat (if perfbench-headline-stream--romacs
                        #'perfbench-headline-stream--romacs-chat #'perfbench-headline-stream--gnu-chat))
         (left (selected-window))
         (right (when (= chats 2) (split-window-right))))
    (setq perfbench-headline-stream--steps steps
          perfbench-headline-stream--gap gap
          perfbench-headline-stream--times nil
          perfbench-headline-stream--chats (mapcar (lambda (id) (funcall make-chat size id)) (number-sequence 1 chats)))
    (cl-mapc #'perfbench-headline-stream--show perfbench-headline-stream--chats (list left right))
    (setq perfbench-headline-stream--bytes
          (mapcar (lambda (chat) (with-current-buffer (car chat) (1- (position-bytes (point-max)))))
                  perfbench-headline-stream--chats))
    (select-window left)
    (redisplay t)
    (unless (cl-every #'perfbench-headline-stream--visible-p perfbench-headline-stream--chats)
      (error "A chat stream is outside its visible window"))
    (perfbench-headline-gui--arm #'perfbench-headline-stream--run done (= chats 2))))

(defun perfbench-headline-stream-result ()
  "Return the job result, key and chunk timings, and initial buffer sizes."
  (append (perfbench-headline-gui-result)
          (list (reverse perfbench-headline-stream--times) perfbench-headline-stream--bytes
                (list (frame-pixel-width) (frame-pixel-height)))))

;;; perfbench-headline-stream.el ends here
