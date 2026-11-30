;;; documents-poppler.el --- PDF documents, by Poppler  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; The PDF backend (documents-backend.el): Poppler's GLib library and cairo,
;; called from Lisp (romacs-foreign.el).  It runs in the engine's process
;; (documents-engine.el).

;;; Code:

(require 'cl-lib)
(require 'documents-backend)
(require 'romacs-foreign)

(define-foreign-library documents-poppler--lib "libpoppler-glib.so.8" "libpoppler-glib.so")
(define-foreign-library documents-poppler--cairo "libcairo.so.2" "libcairo.so")
(define-foreign-library documents-poppler--pixman "libpixman-1.so.0" "libpixman-1.so")
(define-foreign-library documents-poppler--glib "libglib-2.0.so.0" "libglib-2.0.so")
(define-foreign-library documents-poppler--gobject "libgobject-2.0.so.0" "libgobject-2.0.so")

;;;; The bindings

(define-foreign documents-poppler--filename-to-uri (documents-poppler--glib "g_filename_to_uri") :pointer nil
  (file :string) (host :pointer) (error :pointer))
(define-foreign documents-poppler--g-free (documents-poppler--glib "g_free") :void nil (address :pointer))
(define-foreign documents-poppler--unref (documents-poppler--gobject "g_object_unref") :void nil (object :pointer))
(define-foreign documents-poppler--error-free (documents-poppler--glib "g_error_free") :void nil (error :pointer))
(define-foreign documents-poppler--list-free (documents-poppler--glib "g_list_free") :void nil (list :pointer))

(define-foreign documents-poppler--open (documents-poppler--lib "poppler_document_new_from_file") :pointer nil
  (uri :pointer) (password :string) (error :pointer))
(define-foreign documents-poppler--pages (documents-poppler--lib "poppler_document_get_n_pages") :int nil
  (document :pointer))
(define-foreign documents-poppler--title (documents-poppler--lib "poppler_document_get_title") :pointer nil
  (document :pointer))
(define-foreign documents-poppler--page (documents-poppler--lib "poppler_document_get_page") :pointer nil
  (document :pointer) (index :int))
(define-foreign documents-poppler--page-label (documents-poppler--lib "poppler_page_get_label") :pointer nil
  (page :pointer))
(define-foreign documents-poppler--page-size (documents-poppler--lib "poppler_page_get_size") :void nil
  (page :pointer) (width :pointer) (height :pointer))
(define-foreign documents-poppler--page-text (documents-poppler--lib "poppler_page_get_text") :pointer nil
  (page :pointer))
(define-foreign documents-poppler--selected-text (documents-poppler--lib "poppler_page_get_selected_text") :pointer nil
  (page :pointer) (style :int) (area :pointer))
(define-foreign documents-poppler--selected-region (documents-poppler--lib "poppler_page_get_selected_region") :pointer nil
  (page :pointer) (scale :double) (style :int) (area :pointer))
(define-foreign documents-poppler--find (documents-poppler--lib "poppler_page_find_text") :pointer nil
  (page :pointer) (text :string))
(define-foreign documents-poppler--rectangle-free (documents-poppler--lib "poppler_rectangle_free") :void nil
  (rectangle :pointer))
(define-foreign documents-poppler--render (documents-poppler--lib "poppler_page_render") :void nil
  (page :pointer) (cairo :pointer))
(define-foreign documents-poppler--links (documents-poppler--lib "poppler_page_get_link_mapping") :pointer nil
  (page :pointer))
(define-foreign documents-poppler--free-links (documents-poppler--lib "poppler_page_free_link_mapping") :void nil
  (links :pointer))
(define-foreign documents-poppler--find-dest (documents-poppler--lib "poppler_document_find_dest") :pointer nil
  (document :pointer) (name :string))
(define-foreign documents-poppler--dest-free (documents-poppler--lib "poppler_dest_free") :void nil (dest :pointer))
(define-foreign documents-poppler--index (documents-poppler--lib "poppler_index_iter_new") :pointer nil
  (document :pointer))
(define-foreign documents-poppler--index-child (documents-poppler--lib "poppler_index_iter_get_child") :pointer nil
  (iter :pointer))
(define-foreign documents-poppler--index-action (documents-poppler--lib "poppler_index_iter_get_action") :pointer nil
  (iter :pointer))
(define-foreign documents-poppler--index-next (documents-poppler--lib "poppler_index_iter_next") :int nil
  (iter :pointer))
(define-foreign documents-poppler--index-free (documents-poppler--lib "poppler_index_iter_free") :void nil
  (iter :pointer))
(define-foreign documents-poppler--action-free (documents-poppler--lib "poppler_action_free") :void nil
  (action :pointer))

(define-foreign documents-poppler--surface (documents-poppler--cairo "cairo_image_surface_create") :pointer nil
  (format :int) (width :int) (height :int))
(define-foreign documents-poppler--surface-destroy (documents-poppler--cairo "cairo_surface_destroy") :void nil
  (surface :pointer))
(define-foreign documents-poppler--surface-flush (documents-poppler--cairo "cairo_surface_flush") :void nil
  (surface :pointer))
(define-foreign documents-poppler--surface-status (documents-poppler--cairo "cairo_surface_status") :int nil
  (surface :pointer))
(define-foreign documents-poppler--surface-data (documents-poppler--cairo "cairo_image_surface_get_data") :pointer nil
  (surface :pointer))
(define-foreign documents-poppler--surface-stride (documents-poppler--cairo "cairo_image_surface_get_stride") :int nil
  (surface :pointer))
(define-foreign documents-poppler--surface-png (documents-poppler--cairo "cairo_surface_write_to_png") :int nil
  (surface :pointer) (file :string))
(define-foreign documents-poppler--cairo-create (documents-poppler--cairo "cairo_create") :pointer nil
  (surface :pointer))
(define-foreign documents-poppler--cairo-destroy (documents-poppler--cairo "cairo_destroy") :void nil
  (cairo :pointer))
(define-foreign documents-poppler--cairo-scale (documents-poppler--cairo "cairo_scale") :void nil
  (cairo :pointer) (x :double) (y :double))
(define-foreign documents-poppler--cairo-color (documents-poppler--cairo "cairo_set_source_rgb") :void nil
  (cairo :pointer) (red :double) (green :double) (blue :double))
(define-foreign documents-poppler--cairo-operator (documents-poppler--cairo "cairo_set_operator") :void nil
  (cairo :pointer) (operator :int))
(define-foreign documents-poppler--cairo-paint (documents-poppler--cairo "cairo_paint") :void nil (cairo :pointer))
(define-foreign documents-poppler--cairo-rectangle (documents-poppler--cairo "cairo_rectangle") :void nil
  (cairo :pointer) (x :double) (y :double) (width :double) (height :double))
(define-foreign documents-poppler--cairo-fill (documents-poppler--cairo "cairo_fill") :void nil (cairo :pointer))
(define-foreign documents-poppler--region-count (documents-poppler--cairo "cairo_region_num_rectangles") :int nil
  (region :pointer))
(define-foreign documents-poppler--region-destroy (documents-poppler--cairo "cairo_region_destroy") :void nil
  (region :pointer))
(define-foreign documents-poppler--region-rectangle (documents-poppler--cairo "cairo_region_get_rectangle") :void nil
  (region :pointer) (index :int) (rectangle :pointer))

(define-foreign documents-poppler--pixman-bits (documents-poppler--pixman "pixman_image_create_bits") :pointer nil
  (format :uint32) (width :int) (height :int) (bits :pointer) (stride :int))
(define-foreign documents-poppler--pixman-composite (documents-poppler--pixman "pixman_image_composite32") :void nil
  (operator :int) (source :pointer) (mask :pointer) (target :pointer)
  (sx :int32) (sy :int32) (mx :int32) (my :int32) (tx :int32) (ty :int32) (width :int32) (height :int32))
(define-foreign documents-poppler--pixman-unref (documents-poppler--pixman "pixman_image_unref") :int nil
  (image :pointer))

(define-foreign documents-poppler--fopen (nil "fopen") :pointer nil (file :string) (mode :string))
(define-foreign documents-poppler--fwrite (nil "fwrite") :size nil
  (data :pointer) (size :size) (count :size) (stream :pointer))
(define-foreign documents-poppler--fclose (nil "fclose") :int nil (stream :pointer))

(defconst documents-poppler--rectangle '(:struct :double :double :double :double)
  "PopplerRectangle: x1 y1 x2 y2.")
(defconst documents-poppler--cairo-int-rectangle '(:struct :int :int :int :int)
  "cairo_rectangle_int_t: x y width height.")
(defconst documents-poppler--dest '(:struct :int :int :double :double :double :double :double :string)
  "PopplerDest up to its name: type page left bottom right top zoom name.")

(defconst documents-poppler--multiply 14 "CAIRO_OPERATOR_MULTIPLY.")
(defconst documents-poppler--difference 23 "CAIRO_OPERATOR_DIFFERENCE.")
(defconst documents-poppler--xrgb #x20020888 "PIXMAN_x8r8g8b8, cairo's RGB24.")
(defconst documents-poppler--rgb-bytes #x18030888 "PIXMAN_b8g8r8: R, G, B bytes on a little-endian machine.")

;;;; Owned strings, lists and errors

(defun documents-poppler--take-string (address)
  "The C string at ADDRESS, which is freed; nil for null."
  (when address
    (unwind-protect
        (let ((length (car (foreign-call '(nil . "strlen") :size [:pointer] address))))
          (decode-coding-string (foreign-read-bytes address length) 'utf-8))
      (documents-poppler--g-free address))))

(defun documents-poppler--list (list)
  "The addresses LIST, a GList, holds."
  (cl-loop for node = list then (foreign-read node :pointer (foreign-size :pointer))
           while node collect (foreign-read node :pointer)))

(defun documents-poppler--error (place what)
  "Signal `documents-error': WHAT failed, for the GError at PLACE."
  (let* ((error (foreign-read place :pointer))
         (message (and error (foreign-read error :string 8)))
         (code (and error (foreign-read error :int 4))))
    (when error (documents-poppler--error-free error))
    (signal 'documents-error (list what (or message "unknown error") code))))

(defun documents-poppler--uri (file)
  "FILE's URI, a C string the caller frees."
  (or (documents-poppler--filename-to-uri (encode-coding-string (expand-file-name file) 'utf-8) nil nil)
      (signal 'documents-error (list "Not a file name" file))))

;;;; Documents and pages

(cl-defmethod documents-backend-open ((_backend (eql 'pdf)) file password)
  "Open the PDF FILE with PASSWORD."
  (let ((uri (documents-poppler--uri file)))
    (unwind-protect
        (with-foreign-memory ((error :pointer))
          (or (documents-poppler--open uri password error)
              (documents-poppler--error error "Cannot open")))
      (documents-poppler--g-free uri))))

(cl-defmethod documents-backend-close ((_backend (eql 'pdf)) document)
  "Close the PDF DOCUMENT."
  (documents-poppler--unref document))

(cl-defmethod documents-backend-info ((_backend (eql 'pdf)) document)
  "What is known of the PDF DOCUMENT."
  (list :pages (documents-poppler--pages document)
        :title (documents-poppler--take-string (documents-poppler--title document))))

(defun documents-poppler--call-with-page (document page function)
  "Call FUNCTION with PAGE (from 1) of DOCUMENT."
  (let ((object (or (documents-poppler--page document (1- page))
                    (signal 'documents-error (list "No such page" page)))))
    (unwind-protect (funcall function object)
      (documents-poppler--unref object))))

(defmacro documents-poppler--with-page (spec &rest body)
  "Evaluate BODY with SPEC, (VARIABLE DOCUMENT PAGE), bound."
  (declare (indent 1))
  `(documents-poppler--call-with-page ,(nth 1 spec) ,(nth 2 spec) (lambda (,(nth 0 spec)) ,@body)))

(defun documents-poppler--size (page)
  "PAGE's (WIDTH . HEIGHT) in points."
  (with-foreign-memory ((width :double) (height :double))
    (documents-poppler--page-size page width height)
    (cons (foreign-read width :double) (foreign-read height :double))))

(cl-defmethod documents-backend-page ((_backend (eql 'pdf)) document page)
  "PAGE of the PDF DOCUMENT: its size, label and links."
  (documents-poppler--with-page (object document page)
    (let ((size (documents-poppler--size object)))
      (list :page page :width (car size) :height (cdr size)
            :label (documents-poppler--take-string (documents-poppler--page-label object))
            :links (documents-poppler--page-links document object (cdr size))))))

(cl-defmethod documents-backend-label ((_backend (eql 'pdf)) document page)
  "The label of PAGE of the PDF DOCUMENT."
  (documents-poppler--with-page (object document page)
    (documents-poppler--take-string (documents-poppler--page-label object))))

(cl-defmethod documents-backend-text ((_backend (eql 'pdf)) document page)
  "The text of PAGE of the PDF DOCUMENT."
  (documents-poppler--with-page (object document page)
    (documents-poppler--take-string (documents-poppler--page-text object))))

;;;; Links and the outline

(defun documents-poppler--action-target (document action)
  "Where ACTION, a PopplerAction, leads in DOCUMENT: (:page N), (:uri URI) or nil."
  (pcase (foreign-read action :int)
    (2 (let ((dest (foreign-read action :pointer 16)))
         (when dest (documents-poppler--dest-target document dest))))
    (5 (when-let* ((uri (foreign-read action :string 16))) (list :uri uri)))))

(defun documents-poppler--dest-target (document dest)
  "The (:page N) DEST, a PopplerDest, names in DOCUMENT, or nil."
  (pcase-let ((`(,type ,page ,_ ,_ ,_ ,_ ,_ ,name) (foreign-read dest documents-poppler--dest)))
    (cond ((and (= type 9) name)
           (when-let* ((named (documents-poppler--find-dest document name)))
             (unwind-protect
                 (pcase (car (foreign-read named documents-poppler--dest))
                   (9 nil)
                   (_ (documents-poppler--dest-target document named)))
               (documents-poppler--dest-free named))))
          ((> page 0) (list :page page)))))

(defun documents-poppler--page-links (document page height)
  "PAGE's links in DOCUMENT, each (X1 Y1 X2 Y2 TARGET) from the top left.
HEIGHT is the page's, which Poppler counts from the bottom."
  (let ((links (documents-poppler--links page)))
    (unwind-protect
        (cl-loop for link in (documents-poppler--list links)
                 for action = (foreign-read link :pointer (foreign-size documents-poppler--rectangle))
                 for target = (and action (documents-poppler--action-target document action))
                 when target
                 collect (append (documents-poppler--from-top
                                  (foreign-read link documents-poppler--rectangle) height)
                                 (list target)))
      (when links (documents-poppler--free-links links)))))

(defun documents-poppler--from-top (rectangle height)
  "RECTANGLE (X1 Y1 X2 Y2) of a page HEIGHT high, counted from its other end."
  (pcase-let ((`(,x1 ,y1 ,x2 ,y2) rectangle))
    (list x1 (- height (max y1 y2)) x2 (- height (min y1 y2)))))

(cl-defmethod documents-backend-outline ((_backend (eql 'pdf)) document)
  "The outline of the PDF DOCUMENT."
  (documents-poppler--outline document (documents-poppler--index document) 1))

(defun documents-poppler--outline (document iter level)
  "ITER's entries of DOCUMENT's outline and theirs, at LEVEL; ITER is freed."
  (when iter
    (unwind-protect
        (cl-loop append (documents-poppler--outline-entry document iter level)
                 until (= 0 (documents-poppler--index-next iter)))
      (documents-poppler--index-free iter))))

(defun documents-poppler--outline-entry (document iter level)
  "The entry of DOCUMENT's outline at ITER and those under it, at LEVEL."
  (let ((action (documents-poppler--index-action iter)))
    (cons (unwind-protect
              (append (list :level level :title (or (foreign-read action :string 8) ""))
                      (documents-poppler--action-target document action))
            (documents-poppler--action-free action))
          (documents-poppler--outline document (documents-poppler--index-child iter) (1+ level)))))

;;;; Finding and selecting

(cl-defmethod documents-backend-find ((_backend (eql 'pdf)) document page text)
  "Where TEXT is on PAGE of the PDF DOCUMENT."
  (documents-poppler--with-page (object document page)
    (let ((height (cdr (documents-poppler--size object)))
          (found (documents-poppler--find object (encode-coding-string text 'utf-8))))
      (unwind-protect
          (cl-loop for rectangle in (documents-poppler--list found)
                   collect (documents-poppler--from-top
                            (foreign-read rectangle documents-poppler--rectangle) height)
                   do (documents-poppler--rectangle-free rectangle))
        (documents-poppler--list-free found)))))

(cl-defmethod documents-backend-select ((_backend (eql 'pdf)) document page area)
  "The text of PAGE of the PDF DOCUMENT from AREA's one corner to the other."
  (documents-poppler--with-page (object document page)
    (with-foreign-memory ((rectangle (foreign-size documents-poppler--rectangle)))
      (foreign-write rectangle documents-poppler--rectangle area)
      (list :text (documents-poppler--take-string (documents-poppler--selected-text object 0 rectangle))
            :areas (documents-poppler--region-areas
                    (documents-poppler--selected-region object 1.0 0 rectangle))))))

(defun documents-poppler--region-areas (region)
  "REGION's rectangles as (X1 Y1 X2 Y2); it is freed."
  (unwind-protect (documents-poppler--region-rectangles region)
    (documents-poppler--region-destroy region)))

(defun documents-poppler--region-rectangles (region)
  "REGION's rectangles as (X1 Y1 X2 Y2)."
  (with-foreign-memory ((rectangle (foreign-size documents-poppler--cairo-int-rectangle)))
    (cl-loop for i below (documents-poppler--region-count region)
             do (documents-poppler--region-rectangle region i rectangle)
             collect (pcase-let ((`(,x ,y ,width ,height)
                                  (foreign-read rectangle documents-poppler--cairo-int-rectangle)))
                       (list x y (+ x width) (+ y height))))))

;;;; Rendering

(defun documents-poppler--paint (cairo page scale marks invert)
  "Paint PAGE on CAIRO at SCALE under MARKS, its colours inverted when INVERT.
MARKS are (RED GREEN BLUE X1 Y1 X2 Y2), in points from the top left."
  (documents-poppler--cairo-scale cairo scale scale)
  (documents-poppler--cairo-color cairo 1.0 1.0 1.0)
  (documents-poppler--cairo-paint cairo)
  (documents-poppler--render page cairo)
  (documents-poppler--cairo-operator cairo documents-poppler--multiply)
  (pcase-dolist (`(,red ,green ,blue ,x1 ,y1 ,x2 ,y2) marks)
    (documents-poppler--cairo-color cairo red green blue)
    (documents-poppler--cairo-rectangle cairo (float x1) (float y1) (float (- x2 x1)) (float (- y2 y1)))
    (documents-poppler--cairo-fill cairo))
  (when invert
    (documents-poppler--cairo-operator cairo documents-poppler--difference)
    (documents-poppler--cairo-color cairo 1.0 1.0 1.0)
    (documents-poppler--cairo-paint cairo)))

(defun documents-poppler--write-ppm (surface width height file)
  "Write SURFACE, WIDTH (a multiple of 4) by HEIGHT, to FILE as a PPM."
  (let* ((row (* 3 width))
         (bytes (foreign-allocate (* row height)))
         (source (documents-poppler--pixman-bits documents-poppler--xrgb width height
                                                 (documents-poppler--surface-data surface)
                                                 (documents-poppler--surface-stride surface)))
         (target (documents-poppler--pixman-bits documents-poppler--rgb-bytes width height bytes row)))
    (unwind-protect
        (progn
          (documents-poppler--pixman-composite 1 source nil target 0 0 0 0 0 0 width height)
          (documents-poppler--write-file file (format "P6\n%d %d\n255\n" width height) bytes (* row height)))
      (documents-poppler--pixman-unref source)
      (documents-poppler--pixman-unref target)
      (foreign-free bytes))))

(defun documents-poppler--write-file (file header address length)
  "Write HEADER and the LENGTH bytes at ADDRESS to FILE."
  (let* ((stream (or (documents-poppler--fopen (encode-coding-string file 'utf-8) "wb")
                     (signal 'documents-error (list "Cannot write" file))))
         (written (with-foreign-memory ((head (length header)))
                    (foreign-write-bytes head header)
                    (+ (documents-poppler--fwrite head 1 (length header) stream)
                       (documents-poppler--fwrite address 1 length stream)))))
    (unless (and (= 0 (documents-poppler--fclose stream)) (= written (+ (length header) length)))
      (signal 'documents-error (list "Cannot write" file)))))

(cl-defmethod documents-backend-render ((_backend (eql 'pdf)) document page options file)
  "Render PAGE of the PDF DOCUMENT into FILE as OPTIONS say."
  (documents-poppler--with-page (object document page)
    (pcase-let* ((`(,points-wide . ,points-high) (documents-poppler--size object))
                 (width (* 4 (max 1 (round (plist-get options :width) 4))))
                 (scale (/ (float width) points-wide))
                 (height (max 1 (round (* scale points-high))))
                 (surface (documents-poppler--surface 1 width height)))
      (unwind-protect
          (progn
            (unless (= 0 (documents-poppler--surface-status surface))
              (signal 'documents-error (list "Page too large" page width)))
            (let ((cairo (documents-poppler--cairo-create surface)))
              (unwind-protect
                  (documents-poppler--paint cairo object scale (plist-get options :marks) (plist-get options :invert))
                (documents-poppler--cairo-destroy cairo)))
            (documents-poppler--surface-flush surface)
            (if (eq (plist-get options :type) 'png)
                (unless (= 0 (documents-poppler--surface-png surface (encode-coding-string file 'utf-8)))
                  (signal 'documents-error (list "Cannot write" file)))
              (documents-poppler--write-ppm surface width height file)))
        (documents-poppler--surface-destroy surface))
      (list :page page :file file :width width :height height))))

(provide 'documents-poppler)
;;; documents-poppler.el ends here
