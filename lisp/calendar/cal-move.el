;;; cal-move.el --- The feature older code requires for calendar motion  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; The calendar's motion commands (`calendar-forward-day', `calendar-goto-date'
;; and the rest) are calendar-floater.el's, autoloaded.  This file keeps
;; `(require 'cal-move)' working.

;;; Code:

(require 'calendar)

(provide 'cal-move)

;;; cal-move.el ends here
