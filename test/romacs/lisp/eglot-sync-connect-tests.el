;;; eglot-sync-connect-tests.el --- Eglot connects asynchronously by default -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; `eglot-sync-connect' defaults to nil (LISP-EGLOT-ASYNC-CONNECT), so
;; `eglot--connect' never stalls `find-file' waiting for the LSP handshake.

(require 'ert)
(require 'eglot)

(ert-deftest eglot-sync-connect-default-is-nil ()
  "The default `eglot-sync-connect' is nil so LSP connections never block."
  (should (null (default-value 'eglot-sync-connect))))
