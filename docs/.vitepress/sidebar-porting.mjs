export default [
  {
    "text": "Porting",
    "link": "/porting/",
    "collapsed": false,
    "items": [
      {
        "text": "Overview",
        "link": "/porting/"
      },
      {
        "text": "Porting Principles",
        "link": "/porting/principles"
      },
      {
        "text": "Decision Rules",
        "link": "/porting/decision-rules"
      },
      {
        "text": "Porting Invariants",
        "link": "/porting/invariants"
      },
      {
        "text": "Immutable Capability Matrix",
        "link": "/porting/capability-matrix"
      },
      {
        "text": "Foundation",
        "link": "/porting/foundation/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/porting/foundation/"
          },
          {
            "text": "Canonical Paths",
            "link": "/porting/foundation/canonical-paths"
          },
          {
            "text": "Native Build Environment",
            "link": "/porting/foundation/build-environment"
          },
          {
            "text": "Source Integrity",
            "link": "/porting/foundation/source-integrity"
          },
          {
            "text": "Native Compilation",
            "link": "/porting/foundation/native-compilation"
          },
          {
            "text": "Allocator and Memory",
            "link": "/porting/foundation/allocator-memory"
          },
          {
            "text": "Protocol Capabilities",
            "link": "/porting/foundation/protocol-capabilities"
          }
        ]
      },
      {
        "text": "Native Runtime",
        "link": "/porting/runtime/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/porting/runtime/"
          },
          {
            "text": "Source and Endpoint Security",
            "link": "/porting/runtime/source-endpoint-security"
          },
          {
            "text": "Native Semantics",
            "link": "/porting/runtime/native-semantics"
          },
          {
            "text": "WTF-8 Paths",
            "link": "/porting/runtime/wtf8-paths"
          },
          {
            "text": "File and User Identity",
            "link": "/porting/runtime/file-user-identity"
          },
          {
            "text": "Atomic Save and Replace",
            "link": "/porting/runtime/atomic-save"
          },
          {
            "text": "Editor Locks",
            "link": "/porting/runtime/editor-locks"
          },
          {
            "text": "Time-zone Semantics",
            "link": "/porting/runtime/timezones"
          },
          {
            "text": "Native Library Loading",
            "link": "/porting/runtime/native-library-loading"
          },
          {
            "text": "Source Generations",
            "link": "/porting/runtime/source-generations"
          },
          {
            "text": "Native VM Evaluation",
            "link": "/porting/runtime/native-vm"
          },
          {
            "text": "Runtime Parity",
            "link": "/porting/runtime/runtime-parity"
          },
          {
            "text": "Bounded Stack Growth",
            "link": "/porting/runtime/stack-growth"
          },
          {
            "text": "Core Lisp Compatibility",
            "link": "/porting/runtime/lisp-compatibility"
          },
          {
            "text": "Capability Boundaries",
            "link": "/porting/runtime/capability-boundaries"
          }
        ]
      },
      {
        "text": "Lisp Nesting Depth",
        "link": "/porting/lisp-depth/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/porting/lisp-depth/"
          },
          {
            "text": "Where Romacs Spends Native Stack",
            "link": "/porting/lisp-depth/runtime-paths"
          },
          {
            "text": "GNU Emacs",
            "link": "/porting/lisp-depth/gnu-emacs"
          },
          {
            "text": "Neomacs",
            "link": "/porting/lisp-depth/neomacs"
          },
          {
            "text": "Three Engines Compared",
            "link": "/porting/lisp-depth/comparison"
          },
          {
            "text": "Measuring Depth",
            "link": "/porting/lisp-depth/measurements"
          },
          {
            "text": "Nesting Resource Contract",
            "link": "/porting/lisp-depth/resource-contract"
          },
          {
            "text": "Count-and-Grow Design",
            "link": "/porting/lisp-depth/design"
          },
          {
            "text": "Optimized Dispatch on Windows",
            "link": "/porting/lisp-depth/optimized-dispatch"
          },
          {
            "text": "Verification",
            "link": "/porting/lisp-depth/verification"
          },
          {
            "text": "Limits and Open Questions",
            "link": "/porting/lisp-depth/open-questions"
          }
        ]
      },
      {
        "text": "Graphical Host",
        "link": "/porting/gui/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/porting/gui/"
          },
          {
            "text": "Host Integration Contract",
            "link": "/porting/gui/integration-contract"
          },
          {
            "text": "Window and GPU Host",
            "link": "/porting/gui/window-gpu"
          },
          {
            "text": "Fonts and IME",
            "link": "/porting/gui/fonts-ime"
          },
          {
            "text": "Clipboard and Pointer",
            "link": "/porting/gui/clipboard-pointer"
          },
          {
            "text": "Save Integration",
            "link": "/porting/gui/save-integration"
          },
          {
            "text": "Design Constraints",
            "link": "/porting/gui/design-constraints"
          },
          {
            "text": "Verification Contract",
            "link": "/porting/gui/verification-contract"
          },
          {
            "text": "Distribution Boundary",
            "link": "/porting/gui/distribution-boundary"
          }
        ]
      },
      {
        "text": "Native Processes",
        "link": "/porting/processes/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/porting/processes/"
          },
          {
            "text": "Asynchronous Runtime",
            "link": "/porting/processes/asynchronous-runtime"
          },
          {
            "text": "Completion Registry",
            "link": "/porting/processes/completion-registry"
          },
          {
            "text": "Process Creation",
            "link": "/porting/processes/process-creation"
          },
          {
            "text": "Process Events",
            "link": "/porting/processes/process-events"
          },
          {
            "text": "Synchronous Calls",
            "link": "/porting/processes/synchronous-process"
          },
          {
            "text": "Command Execution",
            "link": "/porting/processes/command-execution"
          },
          {
            "text": "Home-directory Semantics",
            "link": "/porting/processes/home-directory"
          },
          {
            "text": "Failure and Recovery",
            "link": "/porting/processes/failure-recovery"
          },
          {
            "text": "Capability Boundary",
            "link": "/porting/processes/capability-boundary"
          }
        ]
      },
      {
        "text": "Agents and Local Services",
        "link": "/porting/agents/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/porting/agents/"
          },
          {
            "text": "Editor-child Agent Host",
            "link": "/porting/agents/editor-child-host"
          },
          {
            "text": "Session Contract",
            "link": "/porting/agents/session-contract"
          },
          {
            "text": "Local Service Integration",
            "link": "/porting/agents/local-services"
          },
          {
            "text": "Private Local Transport",
            "link": "/porting/agents/local-transport"
          },
          {
            "text": "Relay and Delegation",
            "link": "/porting/agents/relay-delegation"
          },
          {
            "text": "Tool Independence",
            "link": "/porting/agents/tool-independence"
          },
          {
            "text": "Persistent Agent Contract",
            "link": "/porting/agents/persistent-contract"
          },
          {
            "text": "Liveness and Stop Channel",
            "link": "/porting/agents/liveness-stop"
          },
          {
            "text": "Endpoint Layout",
            "link": "/porting/agents/endpoint-layout"
          },
          {
            "text": "Replay and Reattachment",
            "link": "/porting/agents/replay-reattachment"
          },
          {
            "text": "Lifecycle and Security",
            "link": "/porting/agents/lifecycle-security"
          }
        ]
      }
    ]
  }
]
