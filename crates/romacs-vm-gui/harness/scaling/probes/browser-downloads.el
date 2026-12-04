;;; browser-downloads.el --- scaling probe  -*- lexical-binding: t -*-

;; A session that has downloaded N files, all ended, runs one more: three
;; hundred of its progress changes are recorded, each followed by the
;; mode line's badge, as a browser buffer's redisplay reads it.  A change
;; finds its record by id and keeps the badge's text, which counts the
;; running downloads alone, so the ended ones cost nothing.  Measured: a
;; slope of 153 instructions an ended download (half of one per change);
;; one pass over the history in the badge measured 4.4 million.  The
;; budget of 1500 leaves room for the first and none for the second.
(scaling-probe browser-downloads :n 2000 :slope 1500
  :setup (progn
           (require 'romacs-browser-downloads)
           (setq romacs-browser-downloads nil)
           (clrhash romacs-browser-downloads--by-id)
           (clrhash romacs-browser-downloads--active)
           (clrhash romacs-browser-downloads--taken)
           (cl-letf (((symbol-function 'message) #'ignore))
             (dotimes (i n)
               (romacs-browser-downloads-update
                1 (list :download (1+ i) :status 'complete :url "https://example.org/f" :path (format "/d/f%d.bin" i)
                        :received 10 :total 10 :speed 0)))
             ;; One round of the body's work on another download: what a
             ;; first round pays once is not counted as the body's.
             (romacs-browser-downloads-update
              1 (list :download (+ n 1) :status 'progress :url "u" :path "/d/w.bin" :received 1 :total 600 :speed 1))
             (romacs-browser-downloads-badge))
           (+ n 2))
  :body (cl-letf (((symbol-function 'message) #'ignore))
          (dotimes (i 300)
            (romacs-browser-downloads-update
             1 (list :download it :status 'progress :url "u" :path "/d/r.bin" :received (1+ i) :total 600 :speed 1))
            (unless (string-prefix-p " ↓2" (romacs-browser-downloads-badge))
              (error "The badge does not count the running downloads")))))
