;;; romacs-mark.el --- Reusable animated Romacs R logo mark -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; An established, reusable Romacs brand mark (`romacs-icon' `romacs')
;; with a subtle light-sweep animation echoed from crates/romacs-logo:
;;
;; - A calm, slow warm-rim breath (~4.2s) over Romacs crimson (#ff5f59,
;;   adapted in Oklab for both dark and light surfaces).
;; - Every 6.0s (matching `romacs-logo::SWEEP'), a soft band of warm
;;   specular light sweeps across the R over 0.65s and settles back.
;; - Callers can nudge it with `romacs-mark-pulse' (e.g. on keystrokes)
;;   or mark it `:active' for a livelier ~1.8s working pulse.
;;
;; One shared 60ms timer drives every live mark instance and cancels
;; itself the moment the last instance unregisters.  Off in batch, under
;; `romacs-motion-reduced', when `romacs-animation' is not t, or on a
;; software display (`romacs--display-animates').

;;; Code:

(require 'cl-lib)
(require 'romacs-chrome)
(require 'romacs-theme)

(defvar romacs-animation)
(defvar romacs-motion-reduced)
(declare-function romacs-icon "romacs-icons" (name &optional face))
(declare-function romacs--display-animates "crates/romacs-vm/src/prims/animate.rs" ())

(defcustom romacs-mark-animate t
  "Whether registered Romacs logo marks animate their light sweep and pulse.
Respects `romacs-animation' and `romacs-motion-reduced'."
  :type 'boolean
  :group 'romacs)

(defface romacs-mark '((t :inherit romacs-mode-line-mark :weight bold))
  "Static Romacs R mark, contrast-adapted to the current theme."
  :group 'romacs)

(defconst romacs-mark-sweep-period 6.0
  "Seconds between specular light sweeps across the R (matches romacs-logo).")

(defconst romacs-mark-glint-duration 0.65
  "Seconds a single specular light sweep takes to cross the R.")

(defconst romacs-mark--ramp-steps 24
  "Number of precomputed Oklab colours in the Romacs mark ramp.")

(defvar romacs-mark--ramp nil
  "Precomputed Oklab hex vector from Romacs crimson to warm specular highlight.")

(defvar romacs-mark--entries nil
  "Live animated mark entries: alist of (ID . PLIST).")

(defvar romacs-mark--timer nil
  "Shared 60ms timer while at least one animated mark is registered.")

;;; Pure light curve and palette

(defun romacs-mark-intensity (elapsed energy active)
  "Light intensity in [0.0, 1.0] at ELAPSED seconds with ENERGY and ACTIVE.
Combines a serene breathing rim light, a periodic 6.0s specular glint
sweep, and decaying interactive pulse ENERGY."
  (let* ((period (if active 1.8 4.2))
         (breath (* (if active 0.55 0.30)
                    (* 0.5 (+ 1.0 (sin (* elapsed (/ (* 2.0 float-pi) period)))))))
         (phase (mod elapsed romacs-mark-sweep-period))
         (glint (if (< phase romacs-mark-glint-duration)
                    (* (if active 1.0 0.92)
                       (* 0.5 (- 1.0 (cos (* 2.0 float-pi (/ phase romacs-mark-glint-duration))))))
                  0.0))
         (pulse (* 0.85 (min 1.0 (max 0.0 (or energy 0.0))))))
    (min 1.0 (max breath glint pulse))))

(defun romacs-mark--build-ramp (base mid peak steps)
  "Vector of STEPS Oklab hex colours interpolating BASE -> MID -> PEAK."
  (let ((vec (make-vector steps nil))
        (half (max 1 (/ (1- steps) 2.0))))
    (dotimes (i steps)
      (let ((hex (if (<= i half)
                     (romacs-color-mix base mid (/ (float i) half))
                   (romacs-color-mix mid peak (/ (- i half) (max 1.0 (- (1- steps) half)))))))
        (aset vec i hex)))
    vec))

(defun romacs-mark--derive (&rest _)
  "Derive `romacs-mark' and the 24-step Oklab light ramp for the active theme."
  (when-let* ((surface (or (face-background 'romacs-layer-glass nil t)
                           (face-background 'default nil t)))
              (hex (romacs-color-hex surface)))
    (let* ((light (> (romacs-color-luminance hex) 0.5))
           (base (romacs-color-legible romacs-chrome-mark-red hex (if light 4.2 3.5)))
           (mid (if light
                    (romacs-color-mix base "#ff6b52" 0.48)
                  (romacs-color-mix base "#ff9473" 0.45)))
           (peak (if light
                     (romacs-color-mix base "#ff9c7a" 0.72)
                   (romacs-color-mix base "#ffe6d6" 0.78))))
      (when base
        (face-spec-set 'romacs-mark `((t :foreground ,base :weight bold)) 'face-defface-spec)
        (setq romacs-mark--ramp (romacs-mark--build-ramp base mid peak romacs-mark--ramp-steps))
        (dolist (pair romacs-mark--entries)
          (plist-put (cdr pair) :last-idx nil))))))

(add-hook 'romacs-chrome-faces-functions #'romacs-mark--derive)
(romacs-mark--derive)

;;; Rendering and lifecycle

(defun romacs-mark--animate-p ()
  "Whether the shared mark timer should tick in this display."
  (and romacs-mark-animate
       (not noninteractive)
       (display-graphic-p)
       (or (not (boundp 'romacs-animation)) (eq romacs-animation t))
       (not (bound-and-true-p romacs-motion-reduced))
       (or (not (fboundp 'romacs--display-animates))
           (eq (romacs--display-animates) t))))

(defun romacs-mark-color (intensity)
  "Hex colour from `romacs-mark--ramp' for INTENSITY in [0.0, 1.0], or nil."
  (when (vectorp romacs-mark--ramp)
    (let ((n (length romacs-mark--ramp)))
      (aref romacs-mark--ramp (min (1- n) (max 0 (floor (* intensity (- n 0.01)))))))))

(defun romacs-mark-string (&optional face)
  "Return the Romacs R logo glyph styled with FACE (default `romacs-mark')."
  (let ((f (or face 'romacs-mark)))
    (or (and (fboundp 'romacs-icon) (romacs-icon 'romacs f))
        (propertize "R" 'face f))))

(defun romacs-mark--apply (entry)
  "Update ENTRY's face and notify `:on-tick' when its colour step changed."
  (let* ((elapsed (max 0.0 (- (float-time) (plist-get entry :start))))
         (intensity (romacs-mark-intensity elapsed (plist-get entry :energy) (plist-get entry :active)))
         (n (if (vectorp romacs-mark--ramp) (length romacs-mark--ramp) 0))
         (idx (and (> n 0) (min (1- n) (max 0 (floor (* intensity (- n 0.01))))))))
    (when (and idx (not (eql idx (plist-get entry :last-idx))))
      (plist-put entry :last-idx idx)
      (let ((face (plist-get entry :face))
            (hex (aref romacs-mark--ramp idx)))
        (when (and face (facep face))
          (set-face-attribute face nil :foreground hex))
        (when-let* ((cb (plist-get entry :on-tick)))
          (funcall cb))))))

(defun romacs-mark--tick ()
  "Advance every live registered Romacs mark entry."
  (if (not (and romacs-mark--entries (romacs-mark--animate-p)))
      (romacs-mark--sync-timer)
    (dolist (pair (copy-sequence romacs-mark--entries))
      (let* ((entry (cdr pair))
             (e (or (plist-get entry :energy) 0.0)))
        (plist-put entry :energy (if (> e 0.02) (* e 0.86) 0.0))
        (romacs-mark--apply entry)))))

(defun romacs-mark--sync-timer ()
  "Start the shared 60ms timer while marks are registered, cancel otherwise."
  (if (and romacs-mark--entries (romacs-mark--animate-p))
      (unless (timerp romacs-mark--timer)
        (setq romacs-mark--timer (run-with-timer 0.06 0.06 #'romacs-mark--tick)))
    (when (timerp romacs-mark--timer)
      (cancel-timer romacs-mark--timer)
      (setq romacs-mark--timer nil))))

(cl-defun romacs-mark-register (id &key (face 'romacs-mark) active on-tick)
  "Register or update animated Romacs mark ID using FACE.
ACTIVE switches to the livelier working pulse; ON-TICK runs with no
arguments whenever FACE's colour step changes."
  (let ((existing (alist-get id romacs-mark--entries nil nil #'equal)))
    (if existing
        (progn
          (plist-put existing :face face)
          (plist-put existing :active active)
          (plist-put existing :on-tick on-tick))
      (let ((entry (list :face face :active active :on-tick on-tick
                         :start (float-time) :energy 0.0 :last-idx nil)))
        (push (cons id entry) romacs-mark--entries)
        (romacs-mark--apply entry))))
  (romacs-mark--sync-timer)
  id)

(defun romacs-mark-set-active (id active)
  "Set whether registered Romacs mark ID uses its ACTIVE pulse."
  (when-let* ((entry (alist-get id romacs-mark--entries nil nil #'equal)))
    (plist-put entry :active active)))

(defun romacs-mark-pulse (id &optional strength)
  "Inject a warm interactive glow pulse of STRENGTH (default 0.9) into ID."
  (when-let* ((entry (alist-get id romacs-mark--entries nil nil #'equal)))
    (plist-put entry :energy (min 1.0 (max (or (plist-get entry :energy) 0.0)
                                           (or strength 0.9))))
    (romacs-mark--apply entry)))

(defun romacs-mark-unregister (id)
  "Stop animating Romacs mark ID and restore its face to rest crimson."
  (when-let* ((pair (assoc id romacs-mark--entries)))
    (let ((face (plist-get (cdr pair) :face)))
      (setq romacs-mark--entries (delq pair romacs-mark--entries))
      (when (and face (facep face) (vectorp romacs-mark--ramp)
                 (not (cl-some (lambda (p) (eq (plist-get (cdr p) :face) face))
                               romacs-mark--entries)))
        (set-face-attribute face nil :foreground (aref romacs-mark--ramp 0)))))
  (romacs-mark--sync-timer))

(provide 'romacs-mark)
;;; romacs-mark.el ends here
