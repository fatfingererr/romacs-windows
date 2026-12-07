"""A session's status from what it did: pure.

  ok             the answer passed every check
  wrong          an answer that failed one, or a task on a public page
                 answered with no tool call (from memory)
  no-answer      the session ended without one
  timeout        it ran past the timeout
  error          it ended in an error of the session's own
  harness-error  the harness failed, not the arm: the session saw tools
                 other than the arm's, never started, or met a usage limit,
                 an API or a login error.  Not an arm's loss; the run stops.
"""
import re

import tasks_lib

HARNESS_TEXT = re.compile(r'usage limit|rate limit|rate_limit|api error|overloaded|authenticat|/login|log in|'
                          r'credit balance|invalid api key|oauth|subscription|payment|billing', re.I)
ARM_STATUSES = ('ok', 'wrong', 'no-answer', 'timeout', 'error')


def classify(task, figures, events, timed_out, timeout, tools_problem, returncode):
    """(status, why) of one session."""
    if tools_problem:
        return 'harness-error', f'tools: {tools_problem}'
    if timed_out:
        return 'timeout', f'over {timeout}s'
    text = figures.get('result_text') or ''
    if figures.get('turns') is None and not figures.get('calls') and figures.get('answer') is None:
        return 'harness-error', f'no session (exit {returncode}): {text[:200]}'
    if figures.get('is_error') and HARNESS_TEXT.search(text):
        return 'harness-error', text[:200]
    if not figures.get('ended') or figures.get('is_error'):
        return 'error', f'exit {returncode}: {text[:200]}'
    if not task['start'].startswith(tasks_lib.FIXTURE) and not figures.get('calls'):
        return 'wrong', 'a public-page task answered with no tool call'
    passed, why = tasks_lib.grade(task, figures.get('answer'), events)
    if passed:
        return 'ok', why
    return ('no-answer' if figures.get('answer') is None else 'wrong'), why
