;;; gnosis-test-model-backend-romacs.el --- The native backend's highlight layers -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; The native backend paints cues in the renderer's highlight layers, a
;; cue set whole or not at all (`gnosis-model-show-cues'), and keeps a
;; layer for the pick.  Batch has no renderer: the model primitives are
;; replaced by a stand-in that records what the backend asks.

;;; Code:
(require 'ert)
(require 'gnosis-model)
(require 'gnosis-model-backend-romacs)

(defun gnosis-test-backend-romacs--cues (n)
  "N distinct object cue targets."
  (cl-loop for i below n collect (list (cons 'id (format "cue-%d" i)) (cons 'kind 'object) (cons 'mesh i))))

(defmacro gnosis-test-backend-romacs--with (&rest body)
  "BODY with a native backend whose model is a stand-in; `asked' holds the
highlight requests, newest first."
  (declare (indent 0))
  `(let ((asked nil)
         (gnosis-model-backend-romacs--cues nil)
         (gnosis-model-backend-romacs--selection nil)
         (gnosis-model-backend-romacs--selected-id nil)
         (gnosis-model-backend-romacs--pending-pick nil))
     (cl-letf (((symbol-function 'gnosis-model-backend-romacs--owned) (lambda () 'model))
               ((symbol-function 'gnosis-model-backend-romacs--layers-p) (lambda () t))
               ((symbol-function 'gnosis-model-backend-romacs--spec) (lambda (target) (list :cue target)))
               ((symbol-function 'romacs-model-set-highlight) (lambda (_model &rest plist) (push plist asked))))
       ,@body)))

(ert-deftest gnosis-backend-romacs-cues-fill-every-layer-but-the-picks ()
  (gnosis-test-backend-romacs--with
    (let ((room (1- romacs-model-max-highlight-layers)))
      ;; As many cues as leave the pick its layer: all painted.
      (should (gnosis-model-backend-romacs-cue (gnosis-test-backend-romacs--cues room)))
      (should (= (length (plist-get (car asked) :layers)) room))
      ;; One more: declined, and no cue stays painted from before.
      (should-not (gnosis-model-backend-romacs-cue (gnosis-test-backend-romacs--cues (1+ room))))
      (should-not gnosis-model-backend-romacs--cues)
      (should-not (plist-get (car asked) :layers)))))

(ert-deftest gnosis-backend-romacs-layers-keep-cues-whole ()
  (let* ((limit romacs-model-max-highlight-layers)
         (cues (make-list (1- limit) 'cue)))
    ;; Cues and a pick fit: both.
    (should (equal (gnosis-model-backend-romacs--fit-layers cues '(pick)) (append cues '(pick))))
    ;; Answers beside them would not: the answers alone, never part of the cues.
    (should (equal (gnosis-model-backend-romacs--fit-layers cues '(wrong answer)) '(wrong answer)))
    ;; Answers alone over the limit: the last of them.
    (should (= (length (gnosis-model-backend-romacs--fit-layers nil (make-list (1+ limit) 'answer))) limit))))

(ert-deftest gnosis-backend-romacs-theme-aware-colors-and-overrides ()
  (let ((gnosis-model-correct-color nil)
        (gnosis-model-wrong-color nil)
        (gnosis-model-cue-color nil)
        (gnosis-model-pick-color nil))
    (cl-letf (((symbol-function 'face-foreground)
               (lambda (face &rest _)
                 (pcase face
                   ('success "#11aa22")
                   ('error "#cc2211")
                   ('link "#2266dd")
                   ('warning "#dd9911")))))
      (should (equal (gnosis-model-backend-color 'correct) "#11aa22"))
      (should (equal (gnosis-model-backend-color 'wrong) "#cc2211"))
      (should (equal (gnosis-model-backend-color 'cue) "#2266dd"))
      (should (equal (gnosis-model-backend-color 'pick) "#dd9911")))
    (cl-letf (((symbol-function 'face-foreground) (lambda (&rest _) "unspecified")))
      (should (string-prefix-p "#" (gnosis-model-backend-color 'correct)))
      (should (string-prefix-p "#" (gnosis-model-backend-color 'wrong)))
      (should (string-prefix-p "#" (gnosis-model-backend-color 'cue)))
      (should (string-prefix-p "#" (gnosis-model-backend-color 'pick)))))
  (let ((gnosis-model-correct-color "#00ff00")
        (gnosis-model-wrong-color "#ff0000")
        (gnosis-model-cue-color "#0000ff")
        (gnosis-model-pick-color "#ffff00"))
    (should (equal (gnosis-model-backend-color 'correct) "#00ff00"))
    (should (equal (gnosis-model-backend-color 'wrong) "#ff0000"))
    (should (equal (gnosis-model-backend-color 'cue) "#0000ff"))
    (should (equal (gnosis-model-backend-color 'pick) "#ffff00"))))

(provide 'gnosis-test-model-backend-romacs)
;;; gnosis-test-model-backend-romacs.el ends here
