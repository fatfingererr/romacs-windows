;;; romacs-agent-gnosis.el --- Gnosis's agent API as Romacs MCP tools -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Gnosis's agent API v1 (lisp/packages/gnosis/gnosis-agent*.el) and
;; approval inbox (gnosis-inbox.el) exposed as five action-dispatched
;; MCP tools: `gnosis_study', `gnosis_tutor', `gnosis_content',
;; `gnosis_cards', and `gnosis_model'.  Each tool lazily loads only its
;; own Gnosis domain library on first call.
;;
;; All API v1 safety and authority invariants hold verbatim: native
;; human answering owns acceptance, nothing here grades or writes
;; review evidence, and opaque tokens keep exact Lisp cursors and
;; preview plans (the newest 256 are kept).  Results are API v1 plists
;; serialised with `json-serialize' (:false-object :false, :null-object nil).

;;; Code:
(require 'cl-lib)
(require 'romacs-mcp)

(declare-function gnosis--ensure-db "gnosis-db" ())
(declare-function gnosis-agent-start-practice "gnosis-agent" (&key thema-ids topic-ids limit policy))
(declare-function gnosis-agent-start-practice-groups "gnosis-agent" (&key tags thema-groups limit policy))
(declare-function gnosis-agent-start-review-groups "gnosis-agent" (&key tags thema-groups limit))
(declare-function gnosis-agent-current-practice "gnosis-agent" ())
(declare-function gnosis-agent-status "gnosis-agent" (session-id))
(declare-function gnosis-agent-results "gnosis-agent" (session-id))
(declare-function gnosis-agent-resume "gnosis-agent" (session-id))
(declare-function gnosis-agent-cancel "gnosis-agent" (session-id))
(declare-function gnosis-agent-sessions "gnosis-agent" (&key connection limit cursor kind))
(declare-function gnosis-agent-start-review-session "gnosis-agent-review" (&key questions goal source))
(declare-function gnosis-agent-review-status "gnosis-agent-review" (session-id))
(declare-function gnosis-agent-review-results "gnosis-agent-review" (session-id))
(declare-function gnosis-agent-review-save-question "gnosis-agent-review" (session-id question-id))
(declare-function gnosis-agent-content-fetch "gnosis-agent-content" (ids))
(declare-function gnosis-agent-content-search "gnosis-agent-content" (&key text tag source-id limit cursor))
(declare-function gnosis-agent-content-vocabulary "gnosis-agent-content" (kind &key limit cursor))
(declare-function gnosis-agent-content-source "gnosis-agent-content" (id))
(declare-function gnosis-agent-content-encounter "gnosis-agent-content" ())
(declare-function gnosis-agent-content-preview "gnosis-agent-content" (owner changes))
(declare-function gnosis-agent-content-apply "gnosis-agent-content" (plan))
(declare-function gnosis-agent-content-create "gnosis-agent-content" (cards &key dry-run))
(declare-function gnosis-inbox-add "gnosis-inbox" (drafts))
(declare-function gnosis-inbox-file "gnosis-inbox" ())
(declare-function gnosis-inbox-entries "gnosis-inbox" (&optional state limit))
(declare-function gnosis-inbox-parse "gnosis-inbox" (text))
(declare-function gnosis-inbox--read "gnosis-inbox" (file))
(declare-function gnosis-leech--close-requests "gnosis-leech" (id state &optional revision))
(declare-function gnosis-agent-model-status "gnosis-agent-model" ())
(declare-function gnosis-agent-model-scenes "gnosis-agent-model" ())
(declare-function gnosis-agent-model-describe "gnosis-agent-model" (resource))
(declare-function gnosis-agent-model-show "gnosis-agent-model" (resource &key view labels highlight))
(declare-function gnosis-agent-model-observe "gnosis-agent-model" (viewer))
(declare-function gnosis-agent-model-close "gnosis-agent-model" (viewer))
(declare-function gnosis-agent-model-card-preview "gnosis-agent-model" (spec))
(declare-function gnosis-agent-model-card-save "gnosis-agent-model" (plan))

;;; Tokens

(defconst romacs-agent-gnosis--kept 256 "Tokens kept.")
(defvar romacs-agent-gnosis--tokens (make-hash-table :test #'equal) "Token to its exact Lisp value.")
(defvar romacs-agent-gnosis--ring (make-vector romacs-agent-gnosis--kept nil)
  "The kept tokens: a new one takes the slot of the oldest.")
(defvar romacs-agent-gnosis--count 0)

(defun romacs-agent-gnosis--token (value)
  "Return an opaque token standing for VALUE, or nil for a nil VALUE."
  (when value
    (let* ((slot (% romacs-agent-gnosis--count romacs-agent-gnosis--kept))
           (token (format "gnosis-%d-%d" (emacs-pid) (cl-incf romacs-agent-gnosis--count))))
      (when (aref romacs-agent-gnosis--ring slot)
        (remhash (aref romacs-agent-gnosis--ring slot) romacs-agent-gnosis--tokens))
      (aset romacs-agent-gnosis--ring slot token)
      (puthash token value romacs-agent-gnosis--tokens)
      token)))

(defun romacs-agent-gnosis--value-of (token)
  "Return the exact value TOKEN stands for, or nil when none was given."
  (cond ((memq token '(nil :null)) nil)
        ((gethash token romacs-agent-gnosis--tokens))
        (t (user-error "Unknown or expired token %S: start again" token))))

;;; JSON arguments to the API's types

(defun romacs-agent-gnosis--arg (arguments name)
  "Return ARGUMENTS' NAME, translating JSON null to nil."
  (let ((value (gethash name arguments)))
    (unless (eq value :null) value)))

(defun romacs-agent-gnosis--req-string (arguments name)
  "Return required string field NAME from ARGUMENTS, or signal `user-error'."
  (let ((value (romacs-agent-gnosis--arg arguments name)))
    (unless (stringp value) (user-error "%s must be a string" name))
    value))

(defun romacs-agent-gnosis--session (arguments)
  "Return required session-id string from ARGUMENTS."
  (romacs-agent-gnosis--req-string arguments "session-id"))

(defun romacs-agent-gnosis--list (value predicate what)
  "Convert JSON array VALUE to a list whose elements satisfy PREDICATE.
WHAT names the field in error messages."
  (cond ((memq value '(nil :null)) nil)
        ((and (vectorp value) (cl-every predicate value)) (append value nil))
        (t (user-error "%s must be an array" what))))

(defun romacs-agent-gnosis--reverse-plist (plist)
  "Return PLIST with key/value pairs in reverse order."
  (let (out)
    (while plist (setq out (cl-list* (car plist) (cadr plist) out) plist (cddr plist)))
    out))

(defun romacs-agent-gnosis--data (value)
  "Convert JSON VALUE to API v1 data.
Objects become keyword plists in their own key order, arrays stay vectors,
null becomes nil, and false stays :false."
  (cond ((hash-table-p value)
         (let (plist)
           (maphash (lambda (key item)
                      (setq plist (cl-list* (intern (concat ":" key))
                                            (romacs-agent-gnosis--data item) plist)))
                    value)
           (romacs-agent-gnosis--reverse-plist plist)))
        ((vectorp value) (vconcat (mapcar #'romacs-agent-gnosis--data value)))
        ((eq value :null) nil)
        (t value)))

(defun romacs-agent-gnosis--record (object keys)
  "Convert JSON OBJECT to a keyword plist in KEYS order, refusing unknown keys."
  (unless (hash-table-p object) (user-error "Expected an object"))
  (maphash (lambda (key _)
             (unless (memq (intern (concat ":" key)) keys) (user-error "Unknown field %s" key)))
           object)
  (cl-loop for key in keys
           for name = (substring (symbol-name key) 1)
           unless (eq (gethash name object :absent) :absent)
           append (list key (romacs-agent-gnosis--data (gethash name object)))))

(defun romacs-agent-gnosis--policy (object)
  "Convert practice POLICY JSON object to an API v1 keyword plist."
  (when (hash-table-p object)
    (let ((plist (romacs-agent-gnosis--record
                  object '(:successes-required :successes-after-failure
                           :consecutive :max-attempts-per-thema))))
      (when (plist-member plist :consecutive)
        (setq plist (plist-put plist :consecutive (eq (plist-get plist :consecutive) t))))
      plist)))

(defun romacs-agent-gnosis--groups (value)
  "Convert JSON array-of-arrays VALUE into a list of integer ID lists."
  (mapcar (lambda (group) (romacs-agent-gnosis--list group #'integerp "Each thema group"))
          (romacs-agent-gnosis--list value #'vectorp "thema-groups")))

(defun romacs-agent-gnosis--records (value keys what)
  "Convert JSON array VALUE of objects into a vector of keyword plists.
KEYS lists allowed fields; WHAT names the field in error messages."
  (unless (vectorp value) (user-error "%s must be an array" what))
  (vconcat (mapcar (lambda (object) (romacs-agent-gnosis--record object keys)) value)))

(defconst romacs-agent-gnosis--change-keys
  '(:id :revision :add-tags :remove-tags :add-sources :remove-sources))

(defconst romacs-agent-gnosis--question-keys
  '(:id :type :question :answer :choices :reference-answer :rubric :hints :parathema :tags :source))

(defconst romacs-agent-gnosis--draft-keys
  '(:type :question :keimenon :answer :choices :hints :hypothesis :parathema
    :tags :aliases :rubric :kind :source :page :span :agent :reason
    :target :target-revision))

;;; Results and registration

(defun romacs-agent-gnosis--json (result)
  "Serialize API v1 RESULT plist to a UTF-8 JSON string."
  (decode-coding-string (json-serialize result :false-object :false :null-object nil) 'utf-8))

(defun romacs-agent-gnosis--paged (result key)
  "Serialize RESULT with its continuation at KEY replaced by a token."
  (romacs-agent-gnosis--json
   (plist-put (copy-sequence result) key (romacs-agent-gnosis--token (plist-get result key)))))

(defun romacs-agent-gnosis--schema (actions properties)
  "Return closed object schema for ACTIONS enum and extra PROPERTIES."
  (let ((props (apply #'romacs-mcp--object
                      "instance" (romacs-mcp--object "type" "string")
                      "action" (romacs-mcp--object "type" "string" "enum" (vconcat actions))
                      (cl-loop for (name . type) in properties
                               append (list name (romacs-mcp--object "type" type))))))
    (romacs-mcp--object "type" "object" "properties" props
                        "required" ["action"] "additionalProperties" :false)))

(defun romacs-agent-gnosis--check-action-args (tool action arguments action-args)
  "Validate that ACTION is known for TOOL and ARGUMENTS uses only allowed keys.
ACTION-ARGS is an alist of (ACTION . ALLOWED-KEYS) pairs; \"action\" and
\"instance\" are always permitted."
  (let ((entry (assoc action action-args)))
    (unless entry (user-error "Unknown %s action: %s" tool action))
    (let ((allowed (cdr entry))
          (bad nil))
      (maphash (lambda (key _value)
                 (unless (or (equal key "action")
                             (equal key "instance")
                             (member key allowed))
                   (push key bad)))
               arguments)
      (when bad
        (user-error "Unsupported argument%s for %s action %s: %s"
                    (if (cdr bad) "s" "")
                    tool action
                    (mapconcat #'identity (sort bad #'string<) ", "))))))

(defun romacs-agent-gnosis--register (name description action-args properties handler)
  "Register consolidated Gnosis MCP tool NAME with ACTION-ARGS and HANDLER.
ACTION-ARGS maps each action name to its list of allowed argument keys."
  (romacs-mcp-register-tool
   name description (romacs-agent-gnosis--schema (mapcar #'car action-args) properties)
   (lambda (arguments)
     (romacs-mcp--instance arguments)
     (let ((action (romacs-agent-gnosis--req-string arguments "action")))
       (romacs-agent-gnosis--check-action-args name action arguments action-args)
       (let ((value (funcall handler action arguments)))
         (if (stringp value) value (romacs-agent-gnosis--json value)))))))

;;; Study tool (lazy-loads `gnosis-agent')

(defun romacs-agent-gnosis--study (action arguments)
  "Dispatch `gnosis_study' ACTION with JSON ARGUMENTS."
  (require 'gnosis-agent)
  (pcase action
    ("start_practice"
     (gnosis-agent-start-practice
      :thema-ids (romacs-agent-gnosis--list (gethash "thema-ids" arguments) #'integerp "thema-ids")
      :topic-ids (romacs-agent-gnosis--list (gethash "topic-ids" arguments) #'stringp "topic-ids")
      :limit (romacs-agent-gnosis--arg arguments "limit")
      :policy (romacs-agent-gnosis--policy (gethash "policy" arguments))))
    ("start_practice_groups"
     (gnosis-agent-start-practice-groups
      :tags (romacs-agent-gnosis--list (gethash "tags" arguments) #'stringp "tags")
      :thema-groups (romacs-agent-gnosis--groups (gethash "thema-groups" arguments))
      :limit (romacs-agent-gnosis--arg arguments "limit")
      :policy (romacs-agent-gnosis--policy (gethash "policy" arguments))))
    ("start_review_groups"
     (gnosis-agent-start-review-groups
      :tags (romacs-agent-gnosis--list (gethash "tags" arguments) #'stringp "tags")
      :thema-groups (romacs-agent-gnosis--groups (gethash "thema-groups" arguments))
      :limit (romacs-agent-gnosis--arg arguments "limit")))
    ("current" (gnosis-agent-current-practice))
    ("status" (gnosis-agent-status (romacs-agent-gnosis--session arguments)))
    ("results" (gnosis-agent-results (romacs-agent-gnosis--session arguments)))
    ("resume" (gnosis-agent-resume (romacs-agent-gnosis--session arguments)))
    ("cancel" (gnosis-agent-cancel (romacs-agent-gnosis--session arguments)))
    ("sessions"
     (romacs-agent-gnosis--paged
      (gnosis-agent-sessions :connection (gnosis--ensure-db)
                             :limit (or (romacs-agent-gnosis--arg arguments "limit") 10)
                             :cursor (romacs-agent-gnosis--value-of (gethash "cursor" arguments))
                             :kind (romacs-agent-gnosis--arg arguments "kind"))
      :next-cursor))
    (_ (user-error "Unknown gnosis_study action: %s" action))))

(romacs-agent-gnosis--register
 "gnosis_study"
 "Manage Gnosis native practice and scheduled review sessions (never grades; human answers natively). \
Actions: start_practice (thema-ids or topic-ids, limit, optional policy), start_practice_groups (tags or \
thema-groups, limit, optional policy), start_review_groups (due items from tags or thema-groups, limit), \
current (active practice reservation or null), status (exact session-id: practice, due, or tutoring), \
results (per-item outcomes of practice or tutoring session-id), resume (schedule unfinished session-id), \
cancel (cancel pending/interrupted session-id keeping evidence), sessions (discover retained sessions: \
optional limit 1..50, cursor token, kind agent-review|practice|due)."
 '(("start_practice" "thema-ids" "topic-ids" "limit" "policy")
   ("start_practice_groups" "tags" "thema-groups" "limit" "policy")
   ("start_review_groups" "tags" "thema-groups" "limit")
   ("current")
   ("status" "session-id")
   ("results" "session-id")
   ("resume" "session-id")
   ("cancel" "session-id")
   ("sessions" "limit" "cursor" "kind"))
 '(("session-id" . "string") ("limit" . "integer") ("cursor" . "string")
   ("kind" . "string") ("policy" . "object") ("thema-ids" . "array")
   ("topic-ids" . "array") ("tags" . "array") ("thema-groups" . "array"))
 #'romacs-agent-gnosis--study)

;;; Tutor tool (lazy-loads `gnosis-agent-review')

(defun romacs-agent-gnosis--tutor (action arguments)
  "Dispatch `gnosis_tutor' ACTION with JSON ARGUMENTS."
  (require 'gnosis-agent-review)
  (pcase action
    ("start"
     (gnosis-agent-start-review-session
      :questions (romacs-agent-gnosis--records
                  (gethash "questions" arguments) romacs-agent-gnosis--question-keys "questions")
      :goal (romacs-agent-gnosis--req-string arguments "goal")
      :source (romacs-agent-gnosis--req-string arguments "source")))
    ("status" (gnosis-agent-review-status (romacs-agent-gnosis--session arguments)))
    ("results" (gnosis-agent-review-results (romacs-agent-gnosis--session arguments)))
    ("save_question"
     (gnosis-agent-review-save-question (romacs-agent-gnosis--session arguments)
                                        (romacs-agent-gnosis--req-string arguments "question-id")))
    (_ (user-error "Unknown gnosis_tutor action: %s" action))))

(romacs-agent-gnosis--register
 "gnosis_tutor"
 "Run local Gnosis tutoring sessions (native answering owns acceptance; no themata or grades created). \
Actions: start (questions array up to 128 records {id, type, question, answer[], choices[], \
reference-answer, rubric, hints[], parathema, tags[], source}, goal, source), status (session-id), \
results (transcript and outcomes for session-id), save_question (save question-id from paused session-id \
as an ordinary thema on explicit request)."
 '(("start" "questions" "goal" "source")
   ("status" "session-id")
   ("results" "session-id")
   ("save_question" "session-id" "question-id"))
 '(("session-id" . "string") ("question-id" . "string") ("questions" . "array")
   ("goal" . "string") ("source" . "string"))
 #'romacs-agent-gnosis--tutor)

;;; Content tool (lazy-loads `gnosis-agent-content')

(defun romacs-agent-gnosis--content-preview (arguments)
  "Preview content organization changes from ARGUMENTS and attach a plan token."
  (let* ((owner (romacs-agent-gnosis--req-string arguments "owner"))
         (changes (romacs-agent-gnosis--records
                   (gethash "changes" arguments) romacs-agent-gnosis--change-keys "changes"))
         (normalized
          (vconcat (mapcar (lambda (change)
                             (let ((sources (plist-get change :add-sources)))
                               (if (vectorp sources)
                                   (plist-put change :add-sources
                                              (vconcat (mapcar (lambda (source)
                                                                 (if (listp source) source
                                                                   (user-error "add-sources holds objects")))
                                                               sources)))
                                 change)))
                           changes)))
         (plan (gnosis-agent-content-preview owner normalized)))
    (romacs-agent-gnosis--json (append plan (list :plan-token (romacs-agent-gnosis--token plan))))))

(defun romacs-agent-gnosis--content (action arguments)
  "Dispatch `gnosis_content' ACTION with JSON ARGUMENTS."
  (require 'gnosis-agent-content)
  (pcase action
    ("search"
     (romacs-agent-gnosis--paged
      (gnosis-agent-content-search :text (or (romacs-agent-gnosis--arg arguments "text") "")
                                   :tag (romacs-agent-gnosis--arg arguments "tag")
                                   :source-id (romacs-agent-gnosis--arg arguments "source-id")
                                   :limit (or (romacs-agent-gnosis--arg arguments "limit") 100)
                                   :cursor (romacs-agent-gnosis--value-of (gethash "cursor" arguments)))
      :next))
    ("fetch"
     (let ((ids (gethash "ids" arguments)))
       (unless (vectorp ids) (user-error "ids must be an array"))
       (gnosis-agent-content-fetch (vconcat (romacs-agent-gnosis--list ids #'stringp "ids")))))
    ("vocabulary"
     (romacs-agent-gnosis--paged
      (gnosis-agent-content-vocabulary (romacs-agent-gnosis--req-string arguments "kind")
                                       :limit (or (romacs-agent-gnosis--arg arguments "limit") 100)
                                       :cursor (romacs-agent-gnosis--value-of (gethash "cursor" arguments)))
      :next))
    ("source" (gnosis-agent-content-source (romacs-agent-gnosis--req-string arguments "id")))
    ("encounter" (gnosis-agent-content-encounter))
    ("preview" (romacs-agent-gnosis--content-preview arguments))
    ("apply" (gnosis-agent-content-apply
              (romacs-agent-gnosis--value-of (romacs-agent-gnosis--req-string arguments "plan-token"))))
    (_ (user-error "Unknown gnosis_content action: %s" action))))

(romacs-agent-gnosis--register
 "gnosis_content"
 "Inspect and organize Gnosis content (tags, sources, search, atomic preview/apply). \
Actions: search (literal text, optional tag, source-id, limit, cursor token), fetch (decimal-string ids \
up to 500), vocabulary (kind \"tags\" or \"sources\", optional limit, cursor), source (indexed Org subtree \
by id), encounter (read-only metadata of running native encounter), preview (owner from fetch + changes \
[{id, revision, add-tags?, remove-tags?, add-sources?, remove-sources?}] -> plan + plan-token), \
apply (atomically apply plan-token)."
 '(("search" "text" "tag" "source-id" "limit" "cursor")
   ("fetch" "ids")
   ("vocabulary" "kind" "limit" "cursor")
   ("source" "id")
   ("encounter")
   ("preview" "owner" "changes")
   ("apply" "plan-token"))
 '(("ids" . "array") ("text" . "string") ("tag" . "string") ("source-id" . "string")
   ("kind" . "string") ("id" . "string") ("limit" . "integer") ("cursor" . "string")
   ("owner" . "string") ("changes" . "array") ("plan-token" . "string"))
 #'romacs-agent-gnosis--content)

;;; Cards tool (lazy-loads `gnosis-agent-content' or `gnosis-inbox')

(defun romacs-agent-gnosis--draft-strings (plist key)
  "Return PLIST's KEY vector as a list of strings, or nil."
  (when-let* ((value (plist-get plist key)))
    (romacs-agent-gnosis--list value #'stringp (substring (symbol-name key) 1))))

(defun romacs-agent-gnosis--draft (object)
  "Convert JSON draft OBJECT to a `gnosis-inbox-add' draft plist."
  (let* ((raw (romacs-agent-gnosis--record object romacs-agent-gnosis--draft-keys))
         (question (plist-get raw :question))
         (keimenon (plist-get raw :keimenon))
         (hyp-keys (cl-remove-if-not (lambda (k) (plist-get raw k)) '(:choices :hints :hypothesis))))
    (when (and question keimenon)
      (user-error "Supply question or keimenon, not both"))
    (when (cdr hyp-keys)
      (user-error "Supply at most one of choices, hints or hypothesis"))
    (list :type (plist-get raw :type)
          :keimenon (or question keimenon)
          :hypothesis (and hyp-keys (romacs-agent-gnosis--draft-strings raw (car hyp-keys)))
          :answer (romacs-agent-gnosis--draft-strings raw :answer)
          :parathema (plist-get raw :parathema)
          :tags (romacs-agent-gnosis--draft-strings raw :tags)
          :aliases (romacs-agent-gnosis--draft-strings raw :aliases)
          :rubric (plist-get raw :rubric)
          :kind (plist-get raw :kind)
          :source (plist-get raw :source)
          :page (plist-get raw :page)
          :span (plist-get raw :span)
          :agent (plist-get raw :agent)
          :reason (plist-get raw :reason)
          :target (plist-get raw :target)
          :target-revision (plist-get raw :target-revision))))

(defun romacs-agent-gnosis--pending-rework-p (entries key target revision)
  "Return non-nil if ENTRIES has a pending rework draft for KEY, TARGET, REVISION."
  (seq-some (lambda (entry)
              (and (eq (plist-get entry :state) 'pending)
                   (equal (plist-get entry :key) key)
                   (eql (plist-get entry :target) target)
                   (equal (plist-get entry :target-revision) revision)))
            entries))

(defun romacs-agent-gnosis--close-rework-requests (drafts results)
  "Close pending leech requests for rework targets/revisions in DRAFTS/RESULTS.
Retries returning `duplicate' still close a matching open request when the
existing draft with the same key, target and revision is pending in the inbox."
  (let ((entries nil) (entries-loaded nil) pairs)
    (cl-mapc (lambda (draft result)
               (let ((target (plist-get draft :target))
                     (revision (plist-get draft :target-revision))
                     (status (plist-get result :status)))
                 (when (and (integerp target)
                            (stringp revision)
                            (not (string-empty-p revision))
                            (member (plist-get draft :kind)
                                    '("rework-replace" "rework-split" "rework-annotate"))
                            (or (eq status 'added)
                                (and (eq status 'duplicate)
                                     (progn
                                       (unless entries-loaded
                                         (setq entries (gnosis-inbox-parse
                                                        (gnosis-inbox--read (gnosis-inbox-file)))
                                               entries-loaded t))
                                       (romacs-agent-gnosis--pending-rework-p
                                        entries (plist-get result :key) target revision)))))
                   (let ((pair (cons target revision)))
                     (unless (member pair pairs)
                       (push pair pairs))))))
             drafts results)
    (when (and pairs (require 'gnosis-leech nil t))
      (dolist (pair (nreverse pairs))
        (gnosis-leech--close-requests (car pair) 'proposed (cdr pair))))))

(defun romacs-agent-gnosis--cards-propose (arguments)
  "Stage draft cards from ARGUMENTS into `gnosis-inbox' without opening the DB."
  (let ((raw (gethash "drafts" arguments)))
    (unless (and (vectorp raw) (> (length raw) 0))
      (user-error "drafts must be a nonempty array of draft objects"))
    (let* ((drafts (mapcar #'romacs-agent-gnosis--draft raw))
           (results (gnosis-inbox-add drafts)))
      (romacs-agent-gnosis--close-rework-requests drafts results)
      (list :inbox (gnosis-inbox-file)
            :results (vconcat
                      (mapcar (lambda (r)
                                (let ((item (list :key (plist-get r :key)
                                                  :status (symbol-name (plist-get r :status)))))
                                  (if-let* ((err (plist-get r :error)))
                                      (append item (list :error err))
                                    item)))
                              results))))))

(defun romacs-agent-gnosis--inbox-item (entry)
  "Convert parsed inbox ENTRY plist to a JSON-safe API plist."
  (let ((thema (plist-get entry :thema)))
    (list :key (plist-get entry :key)
          :state (symbol-name (plist-get entry :state))
          :kind (plist-get entry :kind)
          :source (plist-get entry :source)
          :page (plist-get entry :page)
          :span (plist-get entry :span)
          :agent (plist-get entry :agent)
          :reason (plist-get entry :reason)
          :target (plist-get entry :target)
          :themata (when-let* ((ids (plist-get entry :themata)))
                     (vconcat (mapcar #'number-to-string ids)))
          :type (and thema (downcase (nth 1 thema)))
          :question (and thema (nth 2 thema))
          :tags (and thema (vconcat (nth 6 thema)))
          :error (plist-get entry :error))))

(defun romacs-agent-gnosis--cards-inbox (arguments)
  "Inspect pending and recent proposals in `gnosis-inbox' from ARGUMENTS."
  (let* ((state-name (romacs-agent-gnosis--arg arguments "state"))
         (state (when state-name (intern state-name)))
         (limit (or (romacs-agent-gnosis--arg arguments "limit") 50))
         (summary (gnosis-inbox-entries state limit)))
    (list :inbox (plist-get summary :inbox)
          :counts (plist-get summary :counts)
          :total (plist-get summary :total)
          :items (vconcat (mapcar #'romacs-agent-gnosis--inbox-item (plist-get summary :entries))))))

(defun romacs-agent-gnosis--cards (action arguments)
  "Dispatch `gnosis_cards' ACTION with JSON ARGUMENTS."
  (pcase action
    ("create"
     (require 'gnosis-agent-content)
     (let ((cards (gethash "cards" arguments)))
       (unless (vectorp cards) (user-error "cards must be an array of 1 to 500 records"))
       (gnosis-agent-content-create (vconcat (mapcar #'romacs-agent-gnosis--data cards))
                                    :dry-run (eq (gethash "dry-run" arguments) t))))
    ("propose"
     (require 'gnosis-inbox)
     (romacs-agent-gnosis--cards-propose arguments))
    ("inbox"
     (require 'gnosis-inbox)
     (romacs-agent-gnosis--cards-inbox arguments))
    (_ (user-error "Unknown gnosis_cards action: %s" action))))

(romacs-agent-gnosis--register
 "gnosis_cards"
 "Author Gnosis cards directly or via the learner approval inbox (Gnosis has no decks: use tags; \
model cards use gnosis_model). Actions: create (explicit user-authorized direct creation: cards array \
1..500 {type basic|double|mcq|cloze|mc-cloze|agent-eval, question, answer[], choices[], hints[], \
parathema, rubric, aliases[], tags[], key}, optional dry-run; all-or-none and idempotent by key or \
content), propose (stage drafts array [{type, question, answer[], choices[]|hints[], parathema, \
tags[], aliases[], rubric, kind lecture|contrast|rework-replace|rework-split|rework-annotate, source, \
page, span, agent, reason, target, target-revision}] into inbox.org for learner approval without opening \
the DB), inbox (inspect pending/recent proposals: optional state pending|applied|rejected|duplicate, \
limit)."
 '(("create" "cards" "dry-run")
   ("propose" "drafts")
   ("inbox" "state" "limit"))
 '(("cards" . "array") ("dry-run" . "boolean") ("drafts" . "array")
   ("state" . "string") ("limit" . "integer"))
 #'romacs-agent-gnosis--cards)

;;; Model tool (lazy-loads `gnosis-agent-model')

(defun romacs-agent-gnosis--model-card-preview (arguments)
  "Preview a model card from ARGUMENTS and attach a plan token."
  (dolist (req '("resource" "type" "target"))
    (romacs-agent-gnosis--req-string arguments req))
  (let* ((spec (cl-loop for key in '("resource" "type" "target" "question" "answer" "view"
                                     "cues" "alternates" "tags" "parathema")
                        for value = (romacs-agent-gnosis--arg arguments key)
                        when value append (list (intern (concat ":" key)) value)))
         (plan (gnosis-agent-model-card-preview spec)))
    (romacs-agent-gnosis--json (append plan (list :plan-token (romacs-agent-gnosis--token plan))))))

(defun romacs-agent-gnosis--model (action arguments)
  "Dispatch `gnosis_model' ACTION with JSON ARGUMENTS."
  (require 'gnosis-agent-model)
  (pcase action
    ("status" (gnosis-agent-model-status))
    ("scenes" (gnosis-agent-model-scenes))
    ("describe" (gnosis-agent-model-describe (romacs-agent-gnosis--req-string arguments "resource")))
    ("show"
     (gnosis-agent-model-show (romacs-agent-gnosis--req-string arguments "resource")
                              :view (romacs-agent-gnosis--arg arguments "view")
                              :labels (gethash "labels" arguments t)
                              :highlight (romacs-agent-gnosis--arg arguments "highlight")))
    ("observe" (gnosis-agent-model-observe (romacs-agent-gnosis--req-string arguments "viewer")))
    ("close" (gnosis-agent-model-close (romacs-agent-gnosis--req-string arguments "viewer")))
    ("card_preview" (romacs-agent-gnosis--model-card-preview arguments))
    ("card_save" (gnosis-agent-model-card-save
                  (romacs-agent-gnosis--value-of (romacs-agent-gnosis--req-string arguments "plan-token"))))
    (_ (user-error "Unknown gnosis_model action: %s" action))))

(romacs-agent-gnosis--register
 "gnosis_model"
 "Inspect 3D Gnosis model scenes, drive native viewers, and author model cards (never grades). \
Actions: status (renderer availability and open viewers), scenes (managed scenes list), describe \
(validate resource HEX64/scene.json and list targets), show (open viewer for resource; optional view \
[yaw,pitch,zoom], labels bool, highlight target ids), observe (viewer state, camera and latest click \
observation), close (close viewer and free resources), card_preview (preview find|name model card on \
resource+target; optional question, answer, view, cues, alternates, tags, parathema -> plan + \
plan-token), card_save (save plan-token idempotently)."
 '(("status")
   ("scenes")
   ("describe" "resource")
   ("show" "resource" "view" "labels" "highlight")
   ("observe" "viewer")
   ("close" "viewer")
   ("card_preview" "resource" "type" "target" "question" "answer"
    "view" "cues" "alternates" "tags" "parathema")
   ("card_save" "plan-token"))
 '(("resource" . "string") ("viewer" . "string") ("view" . "array") ("labels" . "boolean")
   ("highlight" . "array") ("type" . "string") ("target" . "string") ("question" . "string")
   ("answer" . "string") ("cues" . "array") ("alternates" . "array") ("tags" . "array")
   ("parathema" . "string") ("plan-token" . "string"))
 #'romacs-agent-gnosis--model)

(provide 'romacs-agent-gnosis)
;;; romacs-agent-gnosis.el ends here
