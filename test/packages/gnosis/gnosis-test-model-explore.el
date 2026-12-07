;;; gnosis-test-model-explore.el --- Model explorer dissection and aim -*- lexical-binding: t; -*-

;; Copyright (C) 2026 Free Software Foundation, Inc.

;;; Commentary:
;; The explorer's display state as data: version 2 scenes name every
;; mesh through fallback object targets; isolate, hide, fade, show-all
;; and palette steps and their undo; agents re-aiming an open viewer in
;; place; a panned view never saving a card; and a viewer shown beside
;; the learner's window without taking it.  Batch has no renderer, so the
;; stand-in backend of gnosis-model-test-support.el draws, and display
;; requests are recorded.

;;; Code:
(require 'ert)
(require 'gnosis-agent-model)
(require 'gnosis-model-explore)
(require 'gnosis-model-test-support)

(defun gnosis-test-model-explore--v2 (targets)
  "A version 2 scene of meshes a, b and c with authored TARGETS."
  `((version . 2)
    (objects ((id . "a") (label . "A")) ((id . "b") (label . "B")) ((id . "c") (label . "C")))
    (targets ,@targets)))

(ert-deftest gnosis-model-explore-v2-scenes-name-untargeted-meshes ()
  (let* ((whole-a '((id . "whole-a") (label . "Whole A") (mesh . "a") (kind . "object")))
         (tip-b '((id . "tip") (label . "Tip") (mesh . "b") (kind . "point")))
         (named-c '((id . "c") (label . "Patch") (mesh . "b") (kind . "region")))
         (scene (gnosis-test-model-explore--v2 (list whole-a tip-b named-c))))
    ;; a has an authored object target and c's ID is taken: only b falls back.
    (should (equal (mapcar (lambda (target) (alist-get 'id target)) (gnosis-model--targets scene))
                   '("whole-a" "tip" "c" "b")))
    (should (equal (car (last (gnosis-model--targets scene)))
                   '((id . "b") (label . "B") (mesh . "b") (kind . "object"))))
    ;; Validation and authoring see only what the scene holds.
    (should (equal (gnosis-model--authored-targets scene) (list whole-a tip-b named-c)))
    (should (equal (mapcar (lambda (target) (alist-get 'id target))
                           (gnosis-model--targets (gnosis-test-model-explore--v2 (list tip-b))))
                   '("tip" "a" "b" "c")))
    ;; Legacy scenes keep projecting each object once.
    (should (equal (mapcar (lambda (target) (alist-get 'id target))
                           (gnosis-model--targets (assq-delete-all 'version (copy-tree scene))))
                   '("a" "b" "c")))))

(ert-deftest gnosis-model-explore-v2-fallbacks-stay-out-of-validation ()
  (gnosis-test-with-db
    (let* ((validated (gnosis-model--scene (gnosis-test-model-targets--fixture) nil nil t))
           (scene (plist-get validated :manifest)))
      (should (equal (gnosis-model--validate-targets scene nil (plist-get validated :counts))
                     (plist-get validated :counts)))
      (should (equal (mapcar (lambda (target) (alist-get 'id target)) (gnosis-model--targets scene))
                     '("whole" "tip" "patch"))))))

(ert-deftest gnosis-model-explore-dissection-steps-are-pure-data ()
  (let* ((all '("a" "b" "c" "d"))
         (whole gnosis-model-explore--whole)
         (hidden (gnosis-model-explore--dissect whole 'hide '("c") all))
         (ghosted (gnosis-model-explore--dissect hidden 'ghost '("a") all))
         (isolated (gnosis-model-explore--dissect ghosted 'isolate '("a") all)))
    (should (equal whole gnosis-model-explore--whole))
    (should (equal (plist-get hidden :hidden) '("c")))
    (should (equal (list (plist-get ghosted :hidden) (plist-get ghosted :ghost)) '(("c") ("a"))))
    ;; Isolating fades the other shown meshes and keeps hidden ones hidden.
    (should (equal (list (plist-get isolated :hidden) (plist-get isolated :ghost)) '(("c") ("b" "d"))))
    (should (equal (plist-get (gnosis-model-explore--dissect isolated 'isolate-hide '("b") all) :hidden)
                   '("a" "c" "d")))
    (should (equal (gnosis-model-explore--dissect isolated 'show-all nil all) whole))
    (should (equal (gnosis-model-explore--display isolated all)
                   '((:mesh "b" :mode ghost) (:mesh "c" :mode hidden) (:mesh "d" :mode ghost))))
    (let* ((gnosis-model-explore-palettes '(nil ("#111111" "#222222")))
           (coloured (gnosis-model-explore--palette hidden all)))
      (should (equal (plist-get coloured :colors)
                     '(("a" . "#111111") ("b" . "#222222") ("c" . "#111111") ("d" . "#222222"))))
      (should (equal (gnosis-model-explore--display coloured all)
                     '((:mesh "a" :mode visible :color "#111111") (:mesh "b" :mode visible :color "#222222")
                       (:mesh "c" :mode hidden :color "#111111") (:mesh "d" :mode visible :color "#222222"))))
      (should (equal (gnosis-model-explore--palette coloured all) (plist-put (copy-sequence hidden) :palette 0))))))

(defmacro gnosis-test-model-explore--viewer (bindings &rest body)
  "Run BODY with BINDINGS around a stand-in viewer of the target fixture scene.
`viewer' is its id and `drawn' the display requests, latest first."
  (declare (indent 1))
  `(gnosis-test-with-db
     (let* ((resource (gnosis-model-import (gnosis-test-model-targets--fixture)))
            (drawn nil) (cued nil)
            ,@bindings)
       (cl-letf (((symbol-function 'gnosis-model-open) #'gnosis-test-model--canvas)
                 ((symbol-function 'gnosis-model--canvas-size) (lambda () 512))
                 ((symbol-function 'gnosis-model-backend-display)
                  (lambda (display) (push display drawn) t))
                 ((symbol-function 'gnosis-model-backend-cue)
                  (lambda (targets) (push targets cued) t)))
         (let ((viewer (gnosis-model-explore-open resource)))
           (unwind-protect (with-current-buffer (gnosis-model-explore--buffer viewer) ,@body)
             (ignore-errors (gnosis-model-explore-close viewer))))))))

(ert-deftest gnosis-model-explore-commands-dissect-the-pick-and-undo ()
  (gnosis-test-model-explore--viewer ()
    (should-error (gnosis-model-explore-hide) :type 'user-error)
    (setf (plist-get gnosis-model-explore--state :pick) '(:mesh "mesh"))
    (gnosis-model-explore-fade)
    (should (equal (car drawn) '((:mesh "mesh" :mode ghost))))
    (gnosis-model-explore-hide)
    (should (equal (car drawn) '((:mesh "mesh" :mode hidden))))
    (gnosis-model-explore-show-all)
    (should (equal (car drawn) nil))
    (gnosis-model-explore-undo)
    (should (equal (car drawn) '((:mesh "mesh" :mode hidden))))
    (gnosis-model-explore-undo)
    (gnosis-model-explore-undo)
    (should (equal (plist-get gnosis-model-explore--state :dissection) gnosis-model-explore--whole))
    (should-error (gnosis-model-explore-undo) :type 'user-error)
    (should (equal (plist-get (gnosis-model-explore-observe viewer) :display) gnosis-model-explore--whole))))

(ert-deftest gnosis-model-explore-panned-views-never-save-a-card ()
  (gnosis-test-model-explore--viewer ()
    (setf (plist-get gnosis-model-explore--state :pick)
          '(:mesh "mesh" :targets ((:id "whole" :label "Whole" :kind "object"))))
    (let ((snapshot (symbol-function 'gnosis-model-backend-snapshot)))
      (cl-letf (((symbol-function 'gnosis-model-backend-snapshot)
                 (lambda () (append (list :ready t :target '(0.5 0 0)) (funcall snapshot))))
                ((symbol-function 'read-string) (lambda (&rest _) (error "Prompted"))))
        (should (string-match-p "cannot pan"
                                (condition-case err (gnosis-model-explore-save-find)
                                  (user-error (error-message-string err)))))))))

(ert-deftest gnosis-model-card-views-refuse-a-panned-camera ()
  (let ((target nil))
    (cl-letf (((symbol-function 'gnosis-model-backend-snapshot)
               (lambda () (list :view '(10 20 2) :target target))))
      (should (equal (gnosis-model--card-view) '(10 20 2)))
      (setq target '(0 0 0))
      (should (equal (gnosis-model--card-view) '(10 20 2)))
      (setq target '(0 -0.5 0))
      (should-error (gnosis-model--card-view) :type 'user-error))))

(ert-deftest gnosis-agent-model-aim-re-aims-an-open-viewer-in-place ()
  (gnosis-test-model-explore--viewer ()
    (let* ((viewers (gnosis-model-explore-viewers))
           (seen (gnosis-agent-model-aim
                  viewer :view [30 -60 2] :labels :false :highlight ["tip"]
                  :layers [(:target "patch" :color "#00ff00")]
                  :display '(:hidden ["tip"] :ghost [] :colors [(:id "mesh" :color "#0000ff")]))))
      (should (equal (gnosis-model-explore-viewers) viewers))
      (should (equal (plist-get seen :view) [30 -60 2]))
      (should (eq (plist-get seen :labels) :false))
      (should (equal (plist-get seen :highlight) ["tip"]))
      (should (equal (plist-get seen :layers) [(:target "patch" :color "#00ff00")]))
      (should (equal (plist-get seen :display)
                     '(:hidden ["mesh"] :ghost [] :colors [(:id "mesh" :color "#0000ff")])))
      (should (equal (mapcar (lambda (target) (list (alist-get 'id target) (alist-get 'color target)))
                             (car cued))
                     '(("tip" nil) ("patch" "#00ff00"))))
      (should (equal (car drawn) '((:mesh "mesh" :mode hidden :color "#0000ff"))))
      ;; One bad key refuses the whole aim and changes nothing.
      (dolist (bad '((:view [0 0 99]) (:highlight ["absent"]) (:display (:hidden ["absent"]))
                     (:layers [(:target "tip" :color "no-such-colour-xyz")]) (:zoom 2)))
        (should-error (apply #'gnosis-agent-model-aim viewer :labels t bad) :type 'user-error))
      (should (equal (gnosis-agent-model-observe viewer) seen))
      (should (equal (plist-get (gnosis-agent-model-display viewer '(:ghost ["mesh"])) :display)
                     '(:hidden [] :ghost ["mesh"] :colors [])))
      (gnosis-model-explore-undo)
      (should (equal (plist-get (gnosis-agent-model-observe viewer) :display)
                     '(:hidden ["mesh"] :ghost [] :colors [(:id "mesh" :color "#0000ff")]))))))

(ert-deftest gnosis-model-explore-beside-keeps-the-selected-window ()
  (gnosis-test-with-db
    (let ((resource (gnosis-model-import (gnosis-test-model-targets--fixture)))
          (window (selected-window)))
      (cl-letf (((symbol-function 'gnosis-model-open) #'gnosis-test-model--canvas)
                ((symbol-function 'gnosis-model--canvas-size) (lambda () 512)))
        (let* ((viewer (gnosis-model-explore-open resource :beside t))
               (buffer (gnosis-model-explore--buffer viewer)))
          (unwind-protect
              (progn
                (should (eq (selected-window) window))
                (should-not (eq (window-buffer window) buffer))
                (should (get-buffer-window buffer)))
            (gnosis-model-explore-close viewer)))))))

(provide 'gnosis-test-model-explore)
;;; gnosis-test-model-explore.el ends here
