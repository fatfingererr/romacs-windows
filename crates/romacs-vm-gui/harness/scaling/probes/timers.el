;;; timers.el --- scaling probe  -*- lexical-binding: t -*-

(scaling-probe timers :n 200
  :known "ticket timers: timer-list is a Lisp list: timer-activate's memq and native walk, and cancel-timer's delq, read every timer"
  :setup nil
  :body (let (timers)
          (dotimes (i n) (push (run-with-timer (+ 3600 i) nil #'ignore) timers))
          (dotimes (_ 20) (sit-for 0))
          (mapc #'cancel-timer timers)))
