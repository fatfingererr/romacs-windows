;;; faces-defface.el --- scaling probe  -*- lexical-binding: t -*-

(scaling-probe faces-defface :n 200
  :setup (mapcar #'intern (scaling--names "scaling-face" n))
  :body (dolist (face it) (custom-declare-face face '((t :weight bold)) "A scaling face." :group 'scaling)))
