;;; gnosis-test-srs-essentials.el --- SRS essentials, families, batch occlusion, mastery & syllabus exams -*- lexical-binding: t; -*-

;; Copyright (C) 2026 Free Software Foundation, Inc.

;;; Commentary:

;; Comprehensive ERT coverage for Wave 1C:
;; - Schema v12 -> v13 migration (including live-DB-like triggers/tables & replay safety)
;; - Batch image occlusion (N cards sharing one immutable revision + family)
;; - Card families & sibling burying across logical days
;; - Real daily new-card limit across multiple batches on the same logical day
;; - Review keymap additions: bury (`b'), in-session undo (`u'), coloured flags (`F')
;; - Computed topic mastery stripes (`unseen'/`practised'/`due'/`weak'/`on-track')
;; - Syllabus-node-scoped exam coverage, FSRS ramp & daily new-card pacing

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'gnosis)
(require 'gnosis-image)
(require 'gnosis-review)
(require 'gnosis-study)
(require 'gnosis-scheduler)
(require 'gnosis-weak)
(require 'gnosis-exam)
(require 'gnosis-feed)
(require 'gnosis-anki)
(require 'gnosis-test-helpers)
(require 'gnosis-test-schema-v8)
(require 'gnosis-fixture-schema-v9)
(require 'gnosis-image-test-support)

;;; Helpers

(defun gnosis-test-srs--create-v12 (&optional live-like)
  "Create a populated schema 12 database on `gnosis-db'.
When LIVE-LIKE is non-nil, add `themata.archived_at_us' plus retained
legacy `review_event'/`review_state' tables and triggers matching the live
v12 schema."
  (let ((gnosis-fixture-v9-ddl
         (if (not live-like) gnosis-fixture-v9-ddl
           (mapcar
            (lambda (sql)
              (cond
               ((string-prefix-p "CREATE TABLE themata " sql)
                (string-replace "accepted_aliases TEXT"
                                "archived_at_us INTEGER, accepted_aliases TEXT" sql))
               ((string-prefix-p "CREATE TABLE thema_tag " sql)
                (string-replace "UNIQUE (thema_id, tag)"
                                "PRIMARY KEY (thema_id, tag)" sql))
               (t sql)))
            gnosis-fixture-v9-ddl))))
    (gnosis-fixture-create-v9))
  (gnosis-db--migrate-v10)
  (gnosis-db--migrate-v11)
  (gnosis-db--migrate-v12)
  (when live-like
    (sqlite-execute
     gnosis-db
     "CREATE TABLE review_state (thema_id INTEGER PRIMARY KEY NOT NULL, note TEXT)")
    (sqlite-execute
     gnosis-db
     "CREATE TABLE review_event (event_id TEXT PRIMARY KEY NOT NULL, thema_id INTEGER NOT NULL)")
    (sqlite-execute
     gnosis-db
     "CREATE TRIGGER themata_archive_requires_state
        BEFORE UPDATE OF archived_at_us ON themata
        WHEN OLD.archived_at_us IS NULL AND NEW.archived_at_us IS NOT NULL
        BEGIN SELECT RAISE(ABORT, 'Legacy archiving is not supported'); END")
    (sqlite-execute
     gnosis-db
     "CREATE TRIGGER review_state_no_delete
        BEFORE DELETE ON review_state
        WHEN EXISTS (SELECT 1 FROM themata WHERE id = OLD.thema_id)
        BEGIN SELECT RAISE(ABORT, 'Retained evidence requires owner deletion'); END"))
  (gnosis-db--check-schema gnosis-db 12))

(defun gnosis-test-srs--accept (id day &optional outcome us)
  "Accept one scheduled review for ID on DAY with OUTCOME and timestamp US."
  (gnosis-scheduler-accept-review
   (gnosis-scheduler-event-id) id (or outcome 'success)
   (or us (+ (* id 1000000) (* (- day 20260000) 1000))) day))

;;; 1. Schema v12 -> v13 migration & replay safety

(ert-deftest gnosis-test-srs-v12-to-v13-preserves-live-schema-and-backfills ()
  "v12 -> v13 preserves live-DB tables/triggers, backfills shared GUIDs, and replays safely."
  (dolist (live-like '(nil t))
    (gnosis-test-with-old-db
      (gnosis-test-srs--create-v12 live-like)
      ;; Two Anki siblings sharing raw source_guid, plus one singleton.
      (sqlite-execute
       gnosis-db
       "INSERT INTO themata (id, type, keimenon, hypothesis, answer, source_guid)
        VALUES (101, '\"cloze\"', '\"A\"', '(\"\")', '(\"x\")', 'f!]n`qCVsp'),
               (102, '\"cloze\"', '\"A\"', '(\"\")', '(\"y\")', 'f!]n`qCVsp'),
               (103, '\"basic\"', '\"Solo\"', '(\"\")', '(\"z\")', 'solo-guid')")
      (dolist (id '(101 102 103))
        (gnosis-scheduler-initialize-thema id 20261001 0))
      (when live-like
        (sqlite-execute gnosis-db "INSERT INTO review_state VALUES (101, 'retained')")
        (sqlite-execute gnosis-db "INSERT INTO review_event VALUES ('ev1', 101)"))
      (gnosis-test-srs--accept 101 20261001 'success 1000001)
      (let ((sched-before (sqlite-select gnosis-db "SELECT * FROM scheduler_state ORDER BY thema_id"))
            (triggers-before (sqlite-select gnosis-db
                                            "SELECT name, sql FROM sqlite_master
                                              WHERE type = 'trigger' ORDER BY name")))
        ;; Migrate and verify idempotent reopen.
        (dotimes (_ 2)
          (gnosis-db-init)
          (should (= 13 (gnosis--db-version)))
          (gnosis-db--check-schema gnosis-db 13))
        ;; Every pre-existing trigger and live-like table row is preserved intact.
        (should (equal triggers-before
                       (sqlite-select gnosis-db
                                      "SELECT name, sql FROM sqlite_master
                                        WHERE type = 'trigger' ORDER BY name")))
        (when live-like
          (should (equal '((101 "retained"))
                         (sqlite-select gnosis-db "SELECT * FROM review_state")))
          (should (equal '(("ev1" 101))
                         (sqlite-select gnosis-db "SELECT * FROM review_event"))))
        ;; Shared source_guid was backfilled into one family; singleton was not.
        (should (equal "guid:f!]n`qCVsp" (gnosis-db-thema-family 101)))
        (should (equal "guid:f!]n`qCVsp" (gnosis-db-thema-family 102)))
        (should (equal '(102) (gnosis-db-family-siblings 101)))
        (should-not (gnosis-db-thema-family 103))
        ;; Burying is non-evidence and never affects FSRS replay/rebuild.
        (gnosis-db-bury-thema 101 20261005)
        (should (gnosis-db-buried-p 101 20261005))
        (should-not (gnosis-db-buried-p 101 20261006))
        (gnosis-scheduler-rebuild-state 101 0)
        (should (equal sched-before
                       (sqlite-select gnosis-db "SELECT * FROM scheduler_state ORDER BY thema_id")))
        ;; Hard deletion cascades cleanly to thema_family and thema_bury.
        (gnosis-delete-themata '(101))
        (should-not (gnosis-db-thema-family 101))
        (should-not (gnosis-db-buried-p 101 20261005))
        (should-not (sqlite-select gnosis-db "PRAGMA foreign_key_check"))))))

(ert-deftest gnosis-test-srs-v12-to-v13-fault-rolls-back ()
  "An interrupted v12 -> v13 migration rolls back cleanly and succeeds on retry."
  (gnosis-test-with-old-db
    (gnosis-test-srs--create-v12)
    (let ((set-version (symbol-function 'gnosis--db-set-version)))
      (cl-letf (((symbol-function 'gnosis--db-set-version)
                 (lambda (target)
                   (funcall set-version target)
                   (when (= target 13) (error "Injected v13 fault")))))
        (should-error (gnosis-db-init)))
      (should (= 12 (gnosis--db-version)))
      (should-not (gnosis-table-exists-p 'thema-family))
      (should-not (gnosis-table-exists-p 'thema-bury))
      (should-not (gnosis-table-exists-p 'exam-nodes)))
    (gnosis-db-init)
    (should (= 13 (gnosis--db-version)))))

;;; 2. Batch image occlusion

(ert-deftest gnosis-test-srs-batch-image-occlusion-shares-revision-and-family ()
  "Batch occlusion creates N cards sharing one revision, policy, tags, links, and family."
  (dolist (policy '("hide-target" "hide-all"))
    (gnosis-test-with-db
      (let* ((file (gnosis-test-image--file))
             (regions '(((id . "t1") (label . "Aorta") (rects . ((0.1 0.1 0.2 0.1))))
                        ((id . "t2") (label . "Vena cava") (rects . ((0.4 0.1 0.2 0.1))))
                        ((id . "t3") (label . "Pulmonary trunk") (rects . ((0.1 0.4 0.2 0.1))))))
             (reference (gnosis-image-import file regions "Atlas" "CC-BY"))
             (gnosis-save-hook nil)
             (ids (gnosis-image-create-occlusion-batch
                   reference policy '("anatomy" "thorax")
                   "See [[id:node-heart][Heart]]" "Identify structure")))
        (should (= 3 (length ids)))
        (let ((families (delete-dups (mapcar #'gnosis-db-thema-family ids))))
          (should (= 1 (length families)))
          (should (string-prefix-p "image-occlusion:" (car families))))
        (cl-loop for id in ids
                 for region in regions
                 do (should (equal "image-occlusion" (gnosis-get 'type 'themata `(= id ,id))))
                    (should (equal "Identify structure" (gnosis-get 'keimenon 'themata `(= id ,id))))
                    (should (equal (list reference (alist-get 'id region) policy)
                                   (gnosis-get 'hypothesis 'themata `(= id ,id))))
                    (should (equal (list (alist-get 'label region))
                                   (gnosis-get 'answer 'themata `(= id ,id))))
                    (should (equal '("anatomy" "thorax")
                                   (sort (gnosis-get-tags-for-ids (list id)) #'string<)))
                    (should (equal '("node-heart")
                                   (gnosis-select 'dest 'thema-links `(= source ,id) t))))))))

(ert-deftest gnosis-test-srs-batch-image-occlusion-interactive-author ()
  "Interactive `gnosis-image-author-occlusion' saves all targets in one pass."
  (gnosis-test-with-db
    (let* ((file (gnosis-test-image--file))
           (regions '(((id . "r1") (label . "Left atrium") (rects . ((0.1 0.1 0.2 0.1))))
                      ((id . "r2") (label . "Right atrium") (rects . ((0.5 0.1 0.2 0.1))))))
           (gnosis-save-hook nil))
      (cl-letf (((symbol-function 'read-file-name) (lambda (&rest _) file))
                ((symbol-function 'gnosis-image-edit-regions) (lambda (_) (copy-tree regions)))
                ((symbol-function 'completing-read) (lambda (&rest _) "hide-all"))
                ((symbol-function 'completing-read-multiple) (lambda (&rest _) '("cardio")))
                ((symbol-function 'read-string)
                 (lambda (prompt &optional initial &rest _)
                   (cond ((string-prefix-p "Question" prompt) (or initial "Name it"))
                         ((string-prefix-p "Parathema" prompt) "Notes")
                         (t "")))))
        (let ((ids (gnosis-image-author-occlusion)))
          (should (= 2 (length ids)))
          (should (equal (gnosis-db-thema-family (car ids))
                         (gnosis-db-thema-family (cadr ids))))
          (should (equal (car (gnosis-get 'hypothesis 'themata `(= id ,(car ids))))
                         (car (gnosis-get 'hypothesis 'themata `(= id ,(cadr ids)))))))))))

(ert-deftest gnosis-test-srs-add-image-thema-all-targets-batch ()
  "`gnosis-add-image-thema' with all-targets option creates N cards in one family."
  (gnosis-test-with-db
    (let* ((file (gnosis-test-image--file))
           (regions '(((id . "p1") (label . "Sternum") (rects . ((0.1 0.1 0.2 0.1))))
                      ((id . "p2") (label . "Clavicle") (rects . ((0.4 0.1 0.2 0.1))))
                      ((id . "p3") (label . "Scapula") (rects . ((0.7 0.1 0.2 0.1))))))
           (gnosis-save-hook nil))
      (cl-letf (((symbol-function 'read-file-name) (lambda (&rest _) file))
                ((symbol-function 'gnosis-image-edit-regions) (lambda (_) (copy-tree regions)))
                ((symbol-function 'completing-read)
                 (lambda (prompt choices &rest _)
                   (if (string-prefix-p "Expected region" prompt)
                       (car (car (last choices)))
                     "hide-target")))
                ((symbol-function 'completing-read-multiple) (lambda (&rest _) '("osteology")))
                ((symbol-function 'read-string)
                 (lambda (prompt &optional initial &rest _)
                   (if (string-prefix-p "Question" prompt) (or initial "Name bone") ""))))
        (let ((ids (gnosis-add-image-thema "image-occlusion")))
          (should (= 3 (length ids)))
          (should (= 1 (length (delete-dups (mapcar #'gnosis-db-thema-family ids))))))))))

;;; 3. Card families & sibling burying

(ert-deftest gnosis-test-srs-sibling-burying-clozes-and-doubles ()
  "Multi-cloze and double families never yield two siblings on the same logical day."
  (gnosis-test-with-db
    (let ((today 20261010)
          (gnosis-new-themata-limit nil)
          (gnosis-bury-siblings t))
      (cl-letf (((symbol-function 'gnosis--today-int) (lambda () today)))
        (let* ((cloze-ids (gnosis-add-thema--cloze
                           "NEW" "cloze"
                           "The {c1:mitral} valve separates {c2:left atrium} and {c3:left ventricle}."
                           nil nil "" '("anat") 0 nil))
               (double-ids (gnosis-add-thema--double
                            "NEW" "double" "Femoral nerve" '("") '("Quadriceps")
                            "" '("anat") 0 nil)))
          (should (= 3 (length cloze-ids)))
          (should (= 2 (length double-ids)))
          ;; Shared family keys exist for both.
          (should (= 1 (length (delete-dups (mapcar #'gnosis-db-thema-family cloze-ids)))))
          (should (= 1 (length (delete-dups (mapcar #'gnosis-db-thema-family double-ids)))))
          ;; Due queue yields at most 1 from cloze family + 1 from double family.
          (let ((due (gnosis-review-get-due-themata)))
            (should (= 2 (length due)))
            (should (= 2 (gnosis-review-count-due)))
            (should (= 1 (length (seq-intersection due cloze-ids))))
            (should (= 1 (length (seq-intersection due double-ids))))
            ;; Reviewing one cloze sibling suppresses all remaining cloze siblings today.
            (let ((first-cloze (car (seq-intersection due cloze-ids))))
              (gnosis-test-srs--accept first-cloze today 'success 10000001)
              (let ((due-after (gnosis-review-get-due-themata)))
                (should (= 1 (length due-after)))
                (should (= 1 (gnosis-review-count-due)))
                (should-not (seq-intersection due-after cloze-ids)))
              ;; Tomorrow, another cloze sibling becomes due.
              (setq today 20261011)
              (let ((due-tomorrow (gnosis-review-get-due-themata)))
                (should (= 1 (length (seq-intersection due-tomorrow cloze-ids))))
                (should-not (memq first-cloze due-tomorrow)))))
          ;; Disabling gnosis-bury-siblings exposes all remaining due siblings.
          (let ((gnosis-bury-siblings nil))
            (should (>= (length (gnosis-review-get-due-themata)) 4))
            (should (= (length (gnosis-review-get-due-themata))
                       (gnosis-review-count-due)))))))))

;;; 4. Real daily new-card limit across multiple batches

(ert-deftest gnosis-test-srs-daily-new-card-limit-across-batches ()
  "Daily new-card limit counts new cards introduced across all batches today."
  (gnosis-test-with-db
    (let ((today 20261015)
          (gnosis-new-themata-limit 3)
          (gnosis-bury-siblings t))
      (cl-letf (((symbol-function 'gnosis--today-int) (lambda () today)))
        (let ((ids (cl-loop for i from 1 to 6
                            collect (gnosis-test--add-basic-thema
                                     (format "Q%d" i) (format "A%d" i) nil nil i))))
          ;; Initially 0 introduced today -> 3 allowed.
          (should (= 3 (length (gnosis-review-get-due-themata))))
          (should (= 3 (gnosis-review-count-due)))
          ;; Introduce 2 new cards in batch 1.
          (gnosis-test-srs--accept (nth 0 ids) today 'success 20000001)
          (let ((ev2 (gnosis-test-srs--accept (nth 1 ids) today 'success 20000002)))
            ;; Batch 2 today only gets 1 more new card!
            (should (= 1 (length (gnosis-review-get-due-themata))))
            (should (= 1 (gnosis-review-count-due)))
            ;; Introduce the 3rd new card -> daily cap reached (0 remaining today).
            (gnosis-test-srs--accept (nth 2 ids) today 'success 20000003)
            (should (= 0 (length (gnosis-review-get-due-themata))))
            (should (= 0 (gnosis-review-count-due)))
            ;; Voiding one introduced card refunds 1 slot in today's budget.
            (gnosis-scheduler-void-review (gnosis-scheduler-event-id)
                                          (plist-get ev2 :event-id))
            (should (= 1 (length (gnosis-review-get-due-themata))))
            (should (= 1 (gnosis-review-count-due))))
          ;; Next logical day resets the daily new-card limit to 3.
          (setq today 20261016)
          (should (= 3 (length (gnosis-review-get-due-themata))))
          (should (= 3 (gnosis-review-count-due))))))))

;;; 5. Review keymap: bury (`b'), in-session undo (`u'), coloured flags (`F')

(ert-deftest gnosis-test-srs-review-bury-and-in-session-undo ()
  "Bury (`b') skips without grading; undo (`u') voids and re-queues inside active session."
  (gnosis-test-with-db
    (let ((today 20261020)
          (gnosis-review-basic-input 'typed)
          (gnosis-monkeytype-enable nil)
          (gnosis-new-themata-limit nil)
          (gnosis-review-summary-function #'ignore)
          (gnosis-vc-auto-push nil))
      (cl-letf (((symbol-function 'gnosis--today-int) (lambda () today))
                ((symbol-function 'gnosis-vc--auto-commit) #'ignore))
        (let* ((id1 (gnosis-test--add-basic-thema "First Q" "A1" nil nil 1))
               (id2 (gnosis-test--add-basic-thema "Second Q" "A2" nil nil 2))
               (id3 (gnosis-test--add-basic-thema "Third Q" "A3" nil nil 3))
               ;; Sequence:
               ;; 1) Card 1 answered A1, accepted (?n)
               ;; 2) Card 2 answered A2, press ?u (undoes card 1!)
               ;; 3) Card 1 re-presented, answered A1, accepted (?n)
               ;; 4) Card 2 answered A2, press ?b (buries card 2 for today!)
               ;; 5) Card 3 answered A3, accepted (?n)
               (answers '("A1" "A2" "A1" "A2" "A3"))
               (actions '(?n ?u ?n ?b ?n))
               (presented nil))
          (should (eq (keymap-lookup gnosis-review-feedback-mode-map "b")
                      #'gnosis-review-feedback-bury))
          (should (eq (keymap-lookup gnosis-review-feedback-mode-map "u")
                      #'gnosis-review-feedback-undo))
          (should (eq (keymap-lookup gnosis-review-feedback-mode-map "F")
                      #'gnosis-review-feedback-color-flag))
          (cl-letf (((symbol-function 'gnosis--read-string-with-input-method)
                     (lambda (&rest _) (pop answers)))
                    ((symbol-function 'gnosis-review--read-action)
                     (lambda (ctx)
                       (push (plist-get ctx :id) presented)
                       (pop actions))))
            (gnosis-review-loop (list id1 id2 id3) 'due))
          ;; Presentation order proves card 1 was re-presented after undo, then card 2 buried, then card 3 done.
          (should (equal (list id1 id2 id1 id2 id3) (nreverse presented)))
          ;; Card 1 has 1 voided event + 1 effective event -> reps = 1.
          (should (= 1 (caar (sqlite-select gnosis-db "SELECT COUNT(*) FROM review_voids"))))
          (should (= 1 (gnosis-get 'reps 'scheduler-state `(= thema-id ,id1))))
          ;; Card 2 was buried (never graded: reps = 0, no review events), excluded today, due tomorrow.
          (should (= 0 (gnosis-get 'reps 'scheduler-state `(= thema-id ,id2))))
          (should (gnosis-db-buried-p id2 today))
          (should-not (gnosis-review-is-due-p id2))
          (should-not (memq id2 (gnosis-review-get-due-themata)))
          (setq today 20261021)
          (should-not (gnosis-db-buried-p id2 today))
          (should (gnosis-review-is-due-p id2))
          ;; Card 3 was graded once.
          (should (= 1 (gnosis-get 'reps 'scheduler-state `(= thema-id ,id3)))))))))

(ert-deftest gnosis-test-srs-color-flags-are-org-safe-tags ()
  "Coloured flags use reserved tags in `thema_tag', stay mutually exclusive, and survive Org edit."
  (gnosis-test-with-db
    (let ((id (gnosis-test--add-basic-thema "Flagged Q" "Ans" '("anat"))))
      (should-not (gnosis-study-thema-flag id))
      (gnosis-study-set-flag id 'red)
      (should (eq 'red (gnosis-study-thema-flag id)))
      (should (member "flag_red" (gnosis-get-tags-for-ids (list id))))
      ;; Switching colour replaces previous flag tag while preserving user tags.
      (gnosis-study-set-flag id 'blue)
      (should (eq 'blue (gnosis-study-thema-flag id)))
      (let ((tags (gnosis-get-tags-for-ids (list id))))
        (should (member "flag_blue" tags))
        (should (member "anat" tags))
        (should-not (member "flag_red" tags))
        ;; Tags remain valid Org heading tags so `gnosis-edit-thema' works.
        (should-not (condition-case err (progn (gnosis-tags--check-org tags) nil)
                      (error err))))
      ;; Badge uses named face.
      (let ((badge (gnosis-study-flag-badge id)))
        (should (equal "Blue" (substring-no-properties badge)))
        (should (eq 'gnosis-flag-blue (get-text-property 0 'face badge))))
      ;; Clearing removes flag tag only.
      (gnosis-study-set-flag id nil)
      (should-not (gnosis-study-thema-flag id))
      (should (equal '("anat") (gnosis-get-tags-for-ids (list id)))))))

;;; 6. Computed topic mastery stripes

(ert-deftest gnosis-test-srs-topic-mastery-all-five-states-and-overlays ()
  "`gnosis-topic-mastery' computes all 5 states and `gnosis-weak-mode' draws named-face overlays."
  (let* ((today 20261020)
         (rows (list
                (list "n-unseen"   1 nil  nil nil      0 20261020 "U" "Unseen"   0 0)
                (list "n-prac"     2 nil  nil nil      0 20261020 "P" "Prac"     0 1)
                (list "n-due"      3 20.0 3.0 20261019 0 20261020 "D" "Due"      2 0)
                (list "n-weak"     4 1.0  9.0 20260901 4 20260902 "W" "Weak"     5 0)
                (list "n-track"    5 40.0 2.5 20261018 0 20261125 "T" "OnTrack"  3 0)))
         (copy (copy-tree rows))
         (result (gnosis-topic-mastery rows today)))
    ;; Pure: input untouched.
    (should (equal copy rows))
    (should (equal '(unseen practised due weak on-track)
                   (mapcar (lambda (n) (plist-get n :state)) result)))
    (should-not (plist-get (nth 0 result) :retention))
    (should (= 1 (plist-get (nth 1 result) :practised)))
    (should (= 1 (plist-get (nth 2 result) :due)))
    (should (= 1 (plist-get (nth 3 result) :weak)))
    (should (> (plist-get (nth 4 result) :retention) 0.9)))
  ;; End-to-end DB + Org buffer overlay verification without mutating Org text.
  (gnosis-test-with-db
    (let* ((gnosis-nodes-dir (expand-file-name "notes" gnosis-test--dir))
           (file (expand-file-name "topics.org" gnosis-nodes-dir))
           (today (gnosis--today-int))
           (yesterday (gnosis--date-to-int (gnosis-date -1)))
           (past40 (gnosis--date-to-int (gnosis-date -40)))
           (org-id-track-globally nil)
           buf)
      (make-directory gnosis-nodes-dir t)
      (with-temp-file file
        (insert ":PROPERTIES:\n:ID: root-t\n:END:\n#+title: Topics\n\n"
                "* Unseen Topic\n:PROPERTIES:\n:ID: t-unseen\n:END:\n"
                "* Practised Topic\n:PROPERTIES:\n:ID: t-prac\n:END:\n"
                "* Due Topic\n:PROPERTIES:\n:ID: t-due\n:END:\n"
                "* Weak Topic\n:PROPERTIES:\n:ID: t-weak\n:END:\n"
                "* Track Topic\n:PROPERTIES:\n:ID: t-track\n:END:\n"))
      (gnosis-nodes-update-file file)
      (let ((c-unseen (gnosis-test--add-basic-thema "U?" "U"))
            (c-prac (gnosis-test--add-basic-thema "P?" "P"))
            (c-due (gnosis-test--add-basic-thema "D?" "D"))
            (c-weak (gnosis-test--add-basic-thema "W?" "W"))
            (c-track (gnosis-test--add-basic-thema "T?" "T")))
        (gnosis--insert-into
         'thema-links
         `([,c-unseen "t-unseen"] [,c-prac "t-prac"] [,c-due "t-due"]
           [,c-weak "t-weak"] [,c-track "t-track"]))
        ;; Practice exposure on c-prac (no scheduled review).
        (gnosis-sqlite-execute
         gnosis-db "INSERT INTO practice_events VALUES ('pe1', ?, 'sess1', 1, 1000000, 3)"
         (list c-prac))
        ;; Due but healthy review on c-due.
        (gnosis-test-srs--accept c-due yesterday 'success 2000001)
        (gnosis-sqlite-execute
         gnosis-db "UPDATE scheduler_state SET due_day = ? WHERE thema_id = ?"
         (list today c-due))
        ;; Weak review history on c-weak.
        (gnosis-test-srs--accept c-weak past40 'failure 2000002)
        (gnosis-test-srs--accept c-weak (gnosis--date-to-int (gnosis-date -30)) 'failure 2000003)
        (gnosis-test-srs--accept c-weak (gnosis--date-to-int (gnosis-date -20)) 'failure 2000004)
        ;; Healthy on-track review on c-track.
        (gnosis-test-srs--accept c-track today 'success 2000005)
        (let ((mastery (gnosis-topic-mastery-nodes)))
          (should (eq 'unseen (plist-get (seq-find (lambda (n) (equal (plist-get n :node) "t-unseen")) mastery) :state)))
          (should (eq 'practised (plist-get (seq-find (lambda (n) (equal (plist-get n :node) "t-prac")) mastery) :state)))
          (should (eq 'due (plist-get (seq-find (lambda (n) (equal (plist-get n :node) "t-due")) mastery) :state)))
          (should (eq 'weak (plist-get (seq-find (lambda (n) (equal (plist-get n :node) "t-weak")) mastery) :state)))
          (should (eq 'on-track (plist-get (seq-find (lambda (n) (equal (plist-get n :node) "t-track")) mastery) :state))))
        (unwind-protect
            (progn
              (setq buf (find-file-noselect file))
              (with-current-buffer buf
                (gnosis-weak-refresh)
                (let* ((before-text (buffer-string))
                       (ovs (gnosis-weak--all-overlays))
                       (by-node (mapcar (lambda (ov)
                                          (cons (overlay-get ov 'gnosis-mastery-node)
                                                (overlay-get ov 'gnosis-mastery)))
                                        ovs)))
                  (should (= 5 (length ovs)))
                  (should (eq 'unseen (cdr (assoc "t-unseen" by-node))))
                  (should (eq 'practised (cdr (assoc "t-prac" by-node))))
                  (should (eq 'due (cdr (assoc "t-due" by-node))))
                  (should (eq 'weak (cdr (assoc "t-weak" by-node))))
                  (should (eq 'on-track (cdr (assoc "t-track" by-node))))
                  ;; Every overlay carries a named face, never mutates Org text.
                  (dolist (ov ovs)
                    (let ((after (overlay-get ov 'after-string)))
                      (should (symbolp (get-text-property (1- (length after)) 'face after)))))
                  (should-not (buffer-modified-p))
                  (gnosis-weak-mode -1)
                  (should-not (gnosis-weak--all-overlays))
                  (should (equal before-text (buffer-string))))))
          (when (buffer-live-p buf)
            (with-current-buffer buf (set-buffer-modified-p nil))
            (kill-buffer buf)))))))

;;; 7. Syllabus-node exam scope & daily new-card pacing

(ert-deftest gnosis-test-srs-exam-syllabus-subtree-scope-and-pacing ()
  "Exam scoped to an Org syllabus subtree traverses headings + `node_links' and computes pacing."
  (gnosis-test-with-db
    ;; Build syllabus file + linked topic note with subheadings + cycle + unrelated file.
    (dolist (row '(["syl-root"  "MUS-Anatomy-syllabus.org" "MUS Anatomy" "0" nil nil nil]
                   ["syl-trunk" "MUS-Anatomy-syllabus.org" "MUS Anatomy:Trunk" "1" nil nil nil]
                   ["syl-limb"  "MUS-Anatomy-syllabus.org" "MUS Anatomy:Limb" "1" nil nil nil]
                   ["trunk-doc" "Trunk.org" "Trunk" "0" nil nil nil]
                   ["trunk-q1"  "Trunk.org" "Trunk:Thoracic wall" "1" nil nil nil]
                   ["other-doc" "Biochem.org" "Biochemistry" "0" nil nil nil]))
      (gnosis--insert-into 'nodes row))
    ;; Syllabus Trunk heading links to Trunk.org; Trunk.org links back (cycle check).
    (gnosis--insert-into 'node-links '(["syl-trunk" "trunk-doc"] ["trunk-doc" "syl-trunk"]))
    (let ((c-trunk-q (gnosis-test--add-basic-thema "Thoracic wall?" "Ribs" '("anat") nil 10))
          (c-limb    (gnosis-test--add-basic-thema "Brachial plexus?" "C5-T1" '("anat") nil 11))
          (c-other   (gnosis-test--add-basic-thema "Glycolysis?" "ATP" '("biochem") nil 12))
          (c-excl    (gnosis-test--add-basic-thema "Skip me?" "No" '("anat" "skip") nil 13)))
      (gnosis--insert-into
       'thema-links
       `([,c-trunk-q "trunk-q1"] [,c-limb "syl-limb"]
         [,c-other "other-doc"] [,c-excl "trunk-q1"]))
      ;; Subtree rooted at syl-trunk includes trunk-doc + trunk-q1, excludes syl-limb & other-doc.
      (should (equal '("syl-trunk" "trunk-doc" "trunk-q1")
                     (gnosis-exam-subtree-nodes gnosis-db '("syl-trunk"))))
      ;; Full syllabus root includes both Trunk and Limb subtrees, excludes Biochem.
      (let* ((exam-id (gnosis-exam-save "Anatomy Final" 20261120 '(nil "skip") 0.95
                                        gnosis-db '("syl-root")))
             (exam (car (gnosis-exam-list))))
        (should (= exam-id (plist-get exam :id)))
        (should (equal '("syl-root") (plist-get exam :nodes)))
        (let ((cov (gnosis-exam-exam-coverage exam gnosis-db 20261101 7)))
          ;; In scope: c-trunk-q and c-limb (c-other outside subtree; c-excl excluded by tag).
          (should (= 2 (plist-get cov :total)))
          (should (equal (list c-trunk-q c-limb) (plist-get cov :unseen)))
          ;; 19 days left - 7 buffer = 12 days -> ceil(2 / 12) = 1 new/day.
          (should (= 1 (plist-get cov :new-per-day)))
          (should (= 7 (plist-get cov :pace-buffer-days))))
        ;; Pacing math edge cases: 25 unseen, 17 days left, 7-day buffer -> window 10 -> 3/day.
        (should (= 3 (gnosis-exam-unseen-pace 25 20261103 20261120 7)))
        ;; Within buffer (5 days left, 7-day buffer) -> all remaining unseen immediately.
        (should (= 12 (gnosis-exam-unseen-pace 12 20261115 20261120 7)))
        ;; Zero unseen -> 0/day; past exam -> nil.
        (should (= 0 (gnosis-exam-unseen-pace 0 20261103 20261120 7)))
        (should-not (gnosis-exam-unseen-pace 5 20261120 20261120 7))
        ;; FSRS exam retention ramping fires for c-trunk-q, NOT for c-other!
        (should (gnosis-exam-review-retention gnosis-db c-trunk-q 20261105 0.9 10.0))
        (should-not (gnosis-exam-review-retention gnosis-db c-other 20261105 0.9 10.0))
        ;; Deleting exam cascades exam_nodes cleanly.
        (gnosis-exam-delete exam-id)
        (should-not (sqlite-select gnosis-db "SELECT * FROM exam_nodes"))))))

;;; 8. Review R1 Regression Tests (S1-S8)

(ert-deftest gnosis-test-srs-s1-exam-subtree-never-escapes-to-parent-or-siblings ()
  "S1: Indexing real Org headings with child->parent links never pulls siblings into scope."
  (gnosis-test-with-db
    (let* ((gnosis-nodes-dir (expand-file-name "notes" gnosis-test--dir))
           (syl-file (expand-file-name "MUS-Anatomy-syllabus.org" gnosis-nodes-dir))
           (trunk-file (expand-file-name "Trunk.org" gnosis-nodes-dir))
           (org-id-track-globally nil))
      (make-directory gnosis-nodes-dir t)
      (with-temp-file syl-file
        (insert ":PROPERTIES:\n:ID: syl-root\n:END:\n#+title: MUS Anatomy\n\n"
                "* Trunk\n:PROPERTIES:\n:ID: syl-trunk\n:END:\n"
                "See [[id:trunk-doc][Trunk]].\n"
                "* Limbs\n:PROPERTIES:\n:ID: syl-limbs\n:END:\n"
                "Upper and lower limbs.\n"))
      (with-temp-file trunk-file
        (insert ":PROPERTIES:\n:ID: trunk-doc\n:END:\n#+title: Trunk\n\n"
                "Back to [[id:syl-root][Syllabus]].\n"
                "* Thoracic wall\n:PROPERTIES:\n:ID: trunk-wall\n:END:\n"))
      (gnosis-nodes-update-file syl-file)
      (gnosis-nodes-update-file trunk-file)
      ;; Verify gnosis-nodes really wrote the child->parent :master edge.
      (should (member "syl-root"
                      (gnosis-select 'dest 'node-links '(= source "syl-trunk") t)))
      (let ((c-trunk (gnosis-test--add-basic-thema "Ribs?" "12" '("anat") nil 501))
            (c-limbs (gnosis-test--add-basic-thema "Humerus?" "Arm" '("anat") nil 502)))
        (gnosis--insert-into 'thema-links `([,c-trunk "trunk-wall"] [,c-limbs "syl-limbs"]))
        (let ((subtree (gnosis-exam-subtree-nodes gnosis-db '("syl-trunk"))))
          (should (member "syl-trunk" subtree))
          (should (member "trunk-doc" subtree))
          (should (member "trunk-wall" subtree))
          (should-not (member "syl-root" subtree))
          (should-not (member "syl-limbs" subtree)))
        (gnosis-exam-save "Trunk Midterm" 20261120 '(nil) 0.95 gnosis-db '("syl-trunk"))
        (let ((rows (gnosis-exam-scope-rows '(nil) gnosis-db '("syl-trunk"))))
          (should (equal (list c-trunk) (mapcar #'car rows))))
        ;; Retention ramp applies to Trunk card, NEVER to sibling Limbs card.
        (should (gnosis-exam-review-retention gnosis-db c-trunk 20261105 0.9 10.0))
        (should-not (gnosis-exam-review-retention gnosis-db c-limbs 20261105 0.9 10.0))))))

(ert-deftest gnosis-test-srs-s2-feed-and-overdue-respect-cap-bury-siblings ()
  "S2: `gnosis-feed' bursts and Overdue respect daily new cap, buries, and sibling burying."
  (gnosis-test-with-db
    (let ((today 20261025)
          (gnosis-new-themata-limit 2)
          (gnosis-bury-siblings t))
      (cl-letf (((symbol-function 'gnosis--today-int) (lambda () today)))
        ;; Two siblings in one new family + two standalone new cards + two overdue siblings + one buried overdue.
        (let ((n-sib1 (gnosis-test--add-basic-thema "NS1" "A" nil nil 1))
              (n-sib2 (gnosis-test--add-basic-thema "NS2" "A" nil nil 2))
              (n-solo1 (gnosis-test--add-basic-thema "N3" "A" nil nil 3))
              (n-solo2 (gnosis-test--add-basic-thema "N4" "A" nil nil 4))
              (o-sib1 (gnosis-test--add-basic-thema "OS1" "A" nil nil 5))
              (o-sib2 (gnosis-test--add-basic-thema "OS2" "A" nil nil 6))
              (o-buried (gnosis-test--add-basic-thema "OB" "A" nil nil 7)))
          (gnosis-db-set-family (list n-sib1 n-sib2) "fam-new")
          (gnosis-db-set-family (list o-sib1 o-sib2) "fam-old")
          (dolist (id (list o-sib1 o-sib2 o-buried))
            (gnosis-sqlite-execute
             gnosis-db "UPDATE scheduler_state SET reps = 1, due_day = ? WHERE thema_id = ?"
             (list 20261020 id)))
          (gnosis-db-bury-thema o-buried today)
          ;; Overdue skips buried card and yields at most 1 of the overdue siblings.
          (let ((overdue (gnosis-review-get-overdue-themata)))
            (should (= 1 (length overdue)))
            (should (= 1 (gnosis-review-count-overdue)))
            (should (memq (car overdue) (list o-sib1 o-sib2)))
            (should-not (memq o-buried overdue)))
          ;; Feed burst 1: at most 1 overdue sibling, at most 2 new cards, never both new siblings.
          (pcase-let ((`(,due1 ,new1) (gnosis-feed--candidates)))
            (should (= 1 (length due1)))
            (should (= 2 (length new1)))
            (should-not (and (memq n-sib1 new1) (memq n-sib2 new1)))
            ;; Accept n-sib1 (1 new card introduced today) and bury n-solo1.
            (gnosis-test-srs--accept n-sib1 today 'success 30000001)
            (gnosis-db-bury-thema n-solo1 today))
          ;; Feed burst 2: remaining daily new budget is 1, n-sib2 suppressed, n-solo1 buried -> only n-solo2!
          (pcase-let ((`(,_due2 ,new2) (gnosis-feed--candidates)))
            (should (equal (list n-solo2) new2))))))))

(ert-deftest gnosis-test-srs-s3-scoped-due-filters-before-sibling-ranking ()
  "S3: Scoped due filters (without-overdue, due-tags) filter before family ranking."
  (gnosis-test-with-db
    (let ((today 20261026)
          (gnosis-new-themata-limit nil)
          (gnosis-bury-siblings t))
      (cl-letf (((symbol-function 'gnosis--today-int) (lambda () today)))
        ;; Family 1: sib-over is overdue, sib-today is due today -> without-overdue must return sib-today.
        (let ((sib-over (gnosis-test--add-basic-thema "Over" "A" '("bio") nil 11))
              (sib-today (gnosis-test--add-basic-thema "Today" "A" '("anat") nil 12)))
          (gnosis-db-set-family (list sib-over sib-today) "fam-scope")
          (gnosis-sqlite-execute
           gnosis-db "UPDATE scheduler_state SET reps = 2, due_day = ? WHERE thema_id = ?"
           (list 20261020 sib-over))
          (gnosis-sqlite-execute
           gnosis-db "UPDATE scheduler_state SET reps = 1, due_day = ? WHERE thema_id = ?"
           (list today sib-today))
          ;; Global due picks the earlier-due sibling (sib-over).
          (should (equal (list sib-over) (gnosis-review-get-due-themata)))
          ;; Without-overdue filters out sib-over BEFORE family ranking, returning sib-today!
          (should (equal (list sib-today)
                         (gnosis-review--selection-ids '(without-overdue))))
          ;; Due-by-tag for "anat" filters BEFORE family ranking, returning sib-today!
          (should (member "anat" (gnosis-review--due-tags)))
          (should (equal (list sib-today)
                         (gnosis-review--selection-ids '(due-tags . (("anat"))))))
          (should (equal (list sib-today)
                         (gnosis-collect-thema-ids :due t :tags '(("anat"))))))))))

(ert-deftest gnosis-test-srs-s4-undo-does-not-resurrect-buried-practice-card ()
  "S4: In topic practice, A->accept, B->bury, C->undo A must never resurrect B."
  (gnosis-test-with-db
    (let ((today 20261027)
          (gnosis-review-basic-input 'typed)
          (gnosis-monkeytype-enable nil)
          (gnosis-review-summary-function #'ignore)
          (gnosis-vc-auto-push nil))
      (cl-letf (((symbol-function 'gnosis--today-int) (lambda () today))
                ((symbol-function 'gnosis-vc--auto-commit) #'ignore))
        (let* ((a (gnosis-test--add-basic-thema "Card A" "A" nil nil 21))
               (b (gnosis-test--add-basic-thema "Card B" "B" nil nil 22))
               (c (gnosis-test--add-basic-thema "Card C" "C" nil nil 23))
               ;; 1) A -> accept, 2) B -> bury, 3) C -> undo A, 4) A -> accept, 5) C -> accept.
               (answers '("A" "B" "C" "A" "C"))
               (actions '(?n ?b ?u ?n ?n))
               (presented nil))
          (cl-letf (((symbol-function 'gnosis--read-string-with-input-method)
                     (lambda (&rest _) (pop answers)))
                    ((symbol-function 'gnosis-review--read-action)
                     (lambda (ctx)
                       (push (plist-get ctx :id) presented)
                       (pop actions))))
            (gnosis-review-loop (list a b c) 'practice))
          (should (equal (list a b c a c) (nreverse presented)))
          (should (= 1 (caar (sqlite-select gnosis-db "SELECT COUNT(*) FROM practice_voids"))))
          (should (gnosis-db-buried-p b today)))))))

(ert-deftest gnosis-test-srs-s5-image-author-occlusion-cold-load ()
  "S5: `gnosis-image-author-occlusion' loads authoring dependencies on a cold Emacs."
  (let* ((bin (expand-file-name invocation-name invocation-directory))
         (gnosis-dir-path (file-name-directory (locate-library "gnosis-image")))
         (compat-dir (file-name-directory (locate-library "compat")))
         (popup-dir (file-name-directory (locate-library "keymap-popup")))
         (tmp (make-temp-file "gnosis-cold-" t))
         (img (expand-file-name "pixel.png" tmp)))
    (unwind-protect
        (progn
          (let ((coding-system-for-write 'no-conversion))
            (write-region
             (base64-decode-string
              "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAIAAABxZ0isAAAADElEQVR4nGNgGIwAAACWAAGzNRKNAAAAAElFTkSuQmCC")
             nil img nil 'silent))
          (with-temp-buffer
            (let ((status
                   (call-process
                    bin nil t nil "--batch"
                    "-L" gnosis-dir-path "-L" compat-dir "-L" popup-dir
                    "--eval"
                    (prin1-to-string
                     `(progn
                        (require 'gnosis-image)
                        (let ((gnosis-dir ,tmp) (gnosis-db nil) (gnosis-testing t))
                          (cl-letf (((symbol-function 'read-file-name) (lambda (&rest _) ,img))
                                    ((symbol-function 'gnosis-image-edit-regions)
                                     (lambda (_) '(((id . "r1") (label . "Aorta")
                                                    (rects . ((0.1 0.1 0.2 0.1)))))))
                                    ((symbol-function 'completing-read) (lambda (&rest _) "hide-target"))
                                    ((symbol-function 'completing-read-multiple) (lambda (&rest _) '("anat")))
                                    ((symbol-function 'read-string)
                                     (lambda (p &optional i &rest _)
                                       (if (string-prefix-p "Question" p) (or i "Q") ""))))
                            (let ((ids (gnosis-image-author-occlusion)))
                              (unless (= 1 (length ids)) (error "Expected 1 card"))))
                          (when gnosis-db (sqlite-close gnosis-db))))))))
              (should (= 0 status)))))
      (delete-directory tmp t))))

(ert-deftest gnosis-test-srs-s6-color-flag-revalidates-db-after-prompt ()
  "S6: Swapping `gnosis-db' during colour-flag prompt refuses write in study and review."
  ;; Part A: `gnosis-study-set-color-flag' in `gnosis-study-mode'.
  (gnosis-test-with-db
    (let ((db-a gnosis-db)
          (id-a (gnosis-test--add-basic-thema "Topic Q" "A" nil nil 61)))
      (gnosis--insert-into 'nodes '(["t1" "t.org" "Topic" "0" nil nil nil]))
      (gnosis--insert-into 'thema-links `([,id-a "t1"]))
      (gnosis-test-with-db
        (let ((db-b gnosis-db))
          (gnosis-test--add-basic-thema "Other Q" "B" nil nil 61)
          (unwind-protect
              (progn
                (setq gnosis-db db-a)
                (save-window-excursion
                  (gnosis-study-topic "t1")
                  (let ((buf (current-buffer)))
                    (unwind-protect
                        (progn
                          (goto-char (point-min))
                          (cl-letf (((symbol-function 'completing-read)
                                     (lambda (&rest _)
                                       (setq gnosis-db db-b)
                                       "Red")))
                            (should-error (gnosis-study-set-color-flag) :type 'user-error)))
                      (kill-buffer buf))))
                (setq gnosis-db db-a)
                (should-not (gnosis-study-thema-flag 61))
                (setq gnosis-db db-b)
                (should-not (gnosis-study-thema-flag 61)))
            (setq gnosis-db db-b))))))
  ;; Part B: Review feedback `?F' action.
  (gnosis-test-with-db
    (let ((db-a gnosis-db)
          (id-a (gnosis-test--add-basic-thema "Rev Q" "A" nil nil 62))
          (gnosis-review-basic-input 'typed)
          (gnosis-monkeytype-enable nil)
          (gnosis-review-summary-function #'ignore))
      (gnosis-test-with-db
        (let ((db-b gnosis-db))
          (gnosis-test--add-basic-thema "Other Q" "B" nil nil 62)
          (unwind-protect
              (progn
                (setq gnosis-db db-a)
                (let ((answers '("A")) (actions '(?F ?n)))
                  (cl-letf (((symbol-function 'gnosis--read-string-with-input-method)
                             (lambda (&rest _) (pop answers)))
                            ((symbol-function 'gnosis-review--read-action)
                             (lambda (&rest _) (pop actions)))
                            ((symbol-function 'completing-read)
                             (lambda (&rest _)
                               (setq gnosis-db db-b)
                               "Red"))
                            ((symbol-function 'gnosis-vc--auto-commit) #'ignore))
                    (should-error (gnosis-review-loop (list id-a) 'due) :type 'user-error)))
                (setq gnosis-db db-a)
                (should-not (gnosis-study-thema-flag 62))
                (setq gnosis-db db-b)
                (should-not (gnosis-study-thema-flag 62)))
            (setq gnosis-db db-b)))))))

(ert-deftest gnosis-test-srs-s7-backfill-skips-inbox-and-anki-populates-families ()
  "S7: v13 backfill skips `inbox:'/`agent:' receipts; fresh Anki imports populate families."
  ;; Part A: v12 -> v13 backfill excludes inbox:key: and agent:key: receipts.
  (gnosis-test-with-old-db
    (gnosis-test-srs--create-v12)
    (sqlite-execute
     gnosis-db
     "INSERT INTO themata (id, type, keimenon, hypothesis, answer, source_guid)
      VALUES (201, '\"basic\"', '\"Split 1\"', '(\"\")', '(\"a\")', 'inbox:key:split-1'),
             (202, '\"basic\"', '\"Split 2\"', '(\"\")', '(\"b\")', 'inbox:key:split-1'),
             (203, '\"basic\"', '\"Agent 1\"', '(\"\")', '(\"c\")', 'agent:key:batch-1'),
             (204, '\"basic\"', '\"Agent 2\"', '(\"\")', '(\"d\")', 'agent:key:batch-1'),
             (205, '\"cloze\"', '\"Anki\"',    '(\"\")', '(\"e\")', 'AnkiNoteGuid1'),
             (206, '\"cloze\"', '\"Anki\"',    '(\"\")', '(\"f\")', 'AnkiNoteGuid1')")
    (dolist (id '(201 202 203 204 205 206))
      (gnosis-scheduler-initialize-thema id 20261001 0))
    (gnosis-db-init)
    (should (= 13 (gnosis--db-version)))
    (should-not (gnosis-db-thema-family 201))
    (should-not (gnosis-db-thema-family 202))
    (should-not (gnosis-db-thema-family 203))
    (should-not (gnosis-db-thema-family 204))
    (should (equal "guid:AnkiNoteGuid1" (gnosis-db-thema-family 205)))
    (should (equal "guid:AnkiNoteGuid1" (gnosis-db-thema-family 206))))
  ;; Part B: Fresh Anki multi-card note import populates `thema_family' immediately.
  (gnosis-test-with-db
    (let ((items '((:type "cloze" :keimenon "A and B" :hypothesis ("") :answer ("A")
                    :parathema "" :guid "FreshNote1" :tags ("anki"))
                   (:type "cloze" :keimenon "A and B" :hypothesis ("") :answer ("B")
                    :parathema "" :guid "FreshNote1" :tags ("anki"))
                   (:type "basic" :keimenon "Solo" :hypothesis ("") :answer ("S")
                    :parathema "" :guid "FreshSolo" :tags ("anki")))))
      (gnosis-anki--insert-pending-chunk gnosis-db items '(301 302 303) 20261028 nil 0)
      (should (equal "guid:FreshNote1" (gnosis-db-thema-family 301)))
      (should (equal "guid:FreshNote1" (gnosis-db-thema-family 302)))
      (should (equal '(302) (gnosis-db-family-siblings 301)))
      (should-not (gnosis-db-thema-family 303)))))

(ert-deftest gnosis-test-srs-s8-mastery-overlays-cleared-on-major-mode-change ()
  "S8: Switching a buffer with mastery stripes to `text-mode' removes all overlays."
  (gnosis-test-with-db
    (let* ((gnosis-nodes-dir (expand-file-name "notes" gnosis-test--dir))
           (file (expand-file-name "mode-change.org" gnosis-nodes-dir))
           (org-id-track-globally nil)
           buf)
      (make-directory gnosis-nodes-dir t)
      (with-temp-file file
        (insert ":PROPERTIES:\n:ID: mc-root\n:END:\n#+title: Mode Change\n\n"
                "* Unseen\n:PROPERTIES:\n:ID: mc-unseen\n:END:\n"
                "* Weak\n:PROPERTIES:\n:ID: mc-weak\n:END:\n"))
      (gnosis-nodes-update-file file)
      (let ((c-unseen (gnosis-test--add-basic-thema "U" "U"))
            (c-weak (gnosis-test--add-basic-thema "W" "W")))
        (gnosis--insert-into 'thema-links `([,c-unseen "mc-unseen"] [,c-weak "mc-weak"]))
        (gnosis-test-srs--accept c-weak (gnosis--date-to-int (gnosis-date -40)) 'failure 4000001)
        (gnosis-test-srs--accept c-weak (gnosis--date-to-int (gnosis-date -30)) 'failure 4000002)
        (gnosis-test-srs--accept c-weak (gnosis--date-to-int (gnosis-date -20)) 'failure 4000003)
        (unwind-protect
            (progn
              (setq buf (find-file-noselect file))
              (with-current-buffer buf
                (gnosis-weak-refresh)
                (should (= 2 (length (gnosis-weak--all-overlays))))
                (text-mode)
                (should-not gnosis-weak-mode)
                (should-not (gnosis-weak--all-overlays))
                (should-not (seq-filter (lambda (ov)
                                          (or (overlay-get ov 'gnosis-weak)
                                              (overlay-get ov 'gnosis-mastery)))
                                        (overlays-in (point-min) (point-max))))))
          (when (buffer-live-p buf)
            (with-current-buffer buf (set-buffer-modified-p nil))
            (kill-buffer buf)))))))

;;; 9. Review R2 Regression Tests (S1, S2, S4)

(ert-deftest gnosis-test-srs-s1-r2-colon-sibling-and-multi-root-union ()
  "S1 R2: Sibling `Trunk: Clinical cases' stays out of `Trunk'; multi-root takes union."
  (gnosis-test-with-db
    (let* ((gnosis-nodes-dir (expand-file-name "notes" gnosis-test--dir))
           (syl-file (expand-file-name "MUS-Anatomy-r2.org" gnosis-nodes-dir))
           (org-id-track-globally nil))
      (make-directory gnosis-nodes-dir t)
      (with-temp-file syl-file
        (insert ":PROPERTIES:\n:ID: syl-root\n:END:\n#+title: MUS Anatomy\n\n"
                "* Trunk\n:PROPERTIES:\n:ID: syl-trunk\n:END:\n"
                "** Ribs\n:PROPERTIES:\n:ID: syl-ribs\n:END:\n"
                "Back-ref to [[id:syl-root][Root]].\n"
                "* Trunk: Clinical cases\n:PROPERTIES:\n:ID: syl-cases\n:END:\n"
                "** Case 1\n:PROPERTIES:\n:ID: syl-case1\n:END:\n"
                "See [[id:syl-trunk][Trunk]].\n"
                "* Limbs\n:PROPERTIES:\n:ID: syl-limbs\n:END:\n"))
      (gnosis-nodes-update-file syl-file)
      ;; Selecting Trunk must NOT match sibling `Trunk: Clinical cases' or its children.
      (let ((trunk-sub (gnosis-exam-subtree-nodes gnosis-db '("syl-trunk"))))
        (should (equal '("syl-ribs" "syl-trunk") trunk-sub))
        (should-not (member "syl-cases" trunk-sub))
        (should-not (member "syl-case1" trunk-sub))
        (should-not (member "syl-root" trunk-sub))
        (should-not (member "syl-limbs" trunk-sub)))
      ;; Selecting both syllabus root and descendant Ribs takes per-root union: Trunk stays!
      (let ((union-sub (gnosis-exam-subtree-nodes gnosis-db '("syl-root" "syl-ribs"))))
        (should (equal '("syl-case1" "syl-cases" "syl-limbs" "syl-ribs" "syl-root" "syl-trunk")
                       union-sub))))))

(ert-deftest gnosis-test-srs-s2-r2-overdue-ignores-negative-and-zero-new-limit ()
  "S2 R2: Overdue selection succeeds when `gnosis-new-themata-limit' is -1 or 0."
  (gnosis-test-with-db
    (let ((today 20261029)
          (gnosis-bury-siblings t))
      (cl-letf (((symbol-function 'gnosis--today-int) (lambda () today)))
        (let ((over-1 (gnosis-test--add-basic-thema "Over 1" "A" nil nil 41))
              (over-2 (gnosis-test--add-basic-thema "Over 2" "B" nil nil 42))
              (_new-1 (gnosis-test--add-basic-thema "New 1" "C" nil nil 43)))
          (dolist (id (list over-1 over-2))
            (gnosis-sqlite-execute
             gnosis-db "UPDATE scheduler_state SET reps = 1, due_day = ? WHERE thema_id = ?"
             (list 20261020 id)))
          (dolist (limit '(-1 0))
            (let ((gnosis-new-themata-limit limit))
              (should (equal (list over-1 over-2) (gnosis-review-get-overdue-themata)))
              (should (= 2 (gnosis-review-count-overdue)))
              (should (= 2 (gnosis-review-count-due 'overdue)))
              (should (equal (list over-1 over-2)
                             (gnosis-review--selection-ids '(overdue)))))))))))

(ert-deftest gnosis-test-srs-s4-r2-practice-undo-preserves-previously-buried-card ()
  "S4 R2: Practice undo restores cards buried earlier in scheduled review, not this batch."
  (gnosis-test-with-db
    (let ((today 20261030)
          (gnosis-review-basic-input 'typed)
          (gnosis-monkeytype-enable nil)
          (gnosis-review-summary-function #'ignore)
          (gnosis-vc-auto-push nil))
      (cl-letf (((symbol-function 'gnosis--today-int) (lambda () today))
                ((symbol-function 'gnosis-vc--auto-commit) #'ignore))
        (let* ((a (gnosis-test--add-basic-thema "Card A" "A" nil nil 51))
               (b (gnosis-test--add-basic-thema "Card B" "B" nil nil 52))
               (c (gnosis-test--add-basic-thema "Card C" "C" nil nil 53))
               ;; 1) A -> accept, 2) B -> undo A, 3) A -> accept, 4) B -> accept, 5) C -> accept.
               (answers '("A" "B" "A" "B" "C"))
               (actions '(?n ?u ?n ?n ?n))
               (presented nil))
          ;; Bury B earlier in scheduled review before starting practice.
          (gnosis-db-bury-thema b today)
          (cl-letf (((symbol-function 'gnosis--read-string-with-input-method)
                     (lambda (&rest _) (pop answers)))
                    ((symbol-function 'gnosis-review--read-action)
                     (lambda (ctx)
                       (push (plist-get ctx :id) presented)
                       (pop actions))))
            (gnosis-review-loop (list a b c) 'practice))
          (should (equal (list a b a b c) (nreverse presented)))
          (should (= 1 (caar (sqlite-select gnosis-db "SELECT COUNT(*) FROM practice_voids")))))))))

(provide 'gnosis-test-srs-essentials)
;;; gnosis-test-srs-essentials.el ends here
