;;; buffer-locals-kill.el --- scaling probe  -*- lexical-binding: t -*-

;; Killing ninety-six buffers with 50 locals each among N locals that 20 other
;; buffers hold: GNU's kill drops the buffer's own `local_var_alist' and touches no
;; other buffer's locals, so N costs it nothing.  The other buffers' count
;; stays fixed, as their list is `buffers''s probe; their locals grow.
;; Held by its slope, instructions per other buffer's local.  Measured
;; 2026-11-17, six runs with each buffer's locals in its own store: -1.31
;; to 0.71, and once 10.89, the collector's noise in a body of 1.2M; 172
;; when a kill listed its bindings by walking every symbol's shared
;; table.  A budget of 25 holds the noise with room and fails any walk.
;; Twelve victims, not eight, since 2026-11-20: a kill that skips the
;; window walk for a buffer no window named left eight under the 1M floor;
;; a walk of every symbol's table showed about 258 with twelve.  Sixteen since
;; 2026-12-01: with buffer_lifecycle.el installed in the VM prelude, twelve
;; did 0.87M.  Ninety-six since 2026-12-03: a cheaper kill left sixteen at
;; 0.46M, and forty-eight at 0.80M.
(scaling-probe buffer-locals-kill :n 2000 :k 4 :slope 25
  :setup (let ((syms (mapcar #'intern (scaling--names "scaling--kill-local" (/ n 20)))))
           (dotimes (b 20)
             (with-current-buffer (get-buffer-create (format " scaling-kill-other-%d" b))
               (dolist (s syms) (set (make-local-variable s) b))))
           (mapcar (lambda (v)
                     (with-current-buffer (get-buffer-create (format " scaling-kill-victim-%d" v))
                       (dotimes (i 50) (set (make-local-variable (nth i syms)) i))
                       (current-buffer)))
                   (number-sequence 0 95)))
  :body (mapc #'kill-buffer it))
