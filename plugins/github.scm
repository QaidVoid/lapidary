;; GitHub PR tracker, written in Steel. Proves the plugin contract crosses
;; the language boundary: this file uses only the ctx surface (upsert!,
;; link!, checkpoint!, http, log, config, cursor).
;;
;; Sync is incremental: PRs are fetched sorted by update time and paging
;; stops at the cursor watermark. Deletion detection happens on full syncs
;; (no cursor); clear the instance cursor to force a full resync.

(define (opt h key fallback)
  (if (hash-contains? h key) (hash-ref h key) fallback))

(define (pr-state pr)
  (if (void? (opt pr 'merged_at void))
      (hash-ref pr 'state)
      "merged"))

(define (sync-repo base token repo since)
  (define url
    (string-append base "/repos/" repo
                   "/pulls?state=all&sort=updated&direction=desc&per_page=100"))
  (define response
    (http (hash 'url url
                'headers (list (list "authorization"
                                     (string-append "Bearer " token))
                               (list "user-agent" "lapidary")))))
  (if (not (equal? (hash-ref response 'status) 200))
      (error "github returned non-200 for" repo)
      #f)
  (upsert! (hash 'kind "repo"
                 'external_id (string-append "gh:repo:" repo)
                 'fields (hash 'name repo)))
  (define changed
    (filter (lambda (pr) (string>? (hash-ref pr 'updated_at) since))
            (hash-ref response 'json)))
  (for-each
   (lambda (pr)
     (define number (hash-ref pr 'number))
     (define pr-id (string-append "gh:" repo ":pr:" (to-string number)))
     (upsert! (hash 'kind "pr"
                    'external_id pr-id
                    'fields (hash 'title (hash-ref pr 'title)
                                  'body (let ((b (opt pr 'body "")))
                                          (if (void? b) "" b))
                                  'state (pr-state pr)
                                  'repo repo
                                  'number number
                                  'author (hash-ref (hash-ref pr 'user) 'login)
                                  'updated_at (hash-ref pr 'updated_at)
                                  'url (hash-ref pr 'html_url))))
     (link! pr-id "belongs-to" (string-append "gh:repo:" repo)))
   changed)
  ;; Watermark: newest updated_at seen (list is sorted descending).
  (if (pair? changed)
      (hash-ref (car changed) 'updated_at)
      since))

(define-tracker
  (hash 'id "github"
        'name "GitHub PRs"
        'kinds
        (list (hash 'id "repo"
                    'fields (list (hash 'id "name" 'type "text" 'search "medium"))
                    'state (hash 'tags #true 'notes #true))
              (hash 'id "pr"
                    'primary #true
                    'fields
                    (list (hash 'id "title" 'type "text" 'search "high")
                          (hash 'id "body" 'type "text" 'search "low")
                          (hash 'id "state" 'type "text" 'facet #true)
                          (hash 'id "repo" 'type "text" 'facet #true)
                          (hash 'id "number" 'type "number" 'sort #true)
                          (hash 'id "author" 'type "text" 'facet #true)
                          (hash 'id "updated_at" 'type "date" 'sort #true)
                          (hash 'id "url" 'type "text"))
                    ;; Upstream owns open/merged/closed: no status primitive.
                    'state (hash 'tags #true
                                 'notes #true
                                 'custom (list (hash 'id "priority"
                                                     'type "enum"
                                                     'values (list "now" "soon" "someday"))))))
        'relations (list (hash 'id "belongs-to" 'from_kind "pr" 'to_kind "repo"))
        'config (list (hash 'id "token" 'type "text" 'secret #true 'required #true)
                      (hash 'id "repos" 'type "textlist" 'required #true)
                      (hash 'id "base_url" 'type "text")))
  (lambda (ctx)
    (define cfg (config))
    (define base (opt cfg 'base_url "https://api.github.com"))
    (define token (hash-ref cfg 'token))
    (define cur (cursor))
    (define since (if (void? cur) "" (opt cur 'since "")))
    (log (string-append "github sync since `" since "`"))
    (define watermark
      (foldl (lambda (repo acc)
               (let ((newest (sync-repo base token repo since)))
                 (if (string>? newest acc) newest acc)))
             since
             (hash-ref cfg 'repos)))
    (if (string>? watermark "")
        (checkpoint! (hash 'since watermark))
        #f)))
