export default [
  {
    "text": "Architecture",
    "link": "/architecture/",
    "collapsed": false,
    "items": [
      {
        "text": "Overview",
        "link": "/architecture/"
      },
      {
        "text": "System Layers",
        "link": "/architecture/system-layers"
      },
      {
        "text": "Primary Interaction Path",
        "link": "/architecture/interaction-path"
      },
      {
        "text": "Design Principles",
        "link": "/architecture/design-principles"
      },
      {
        "text": "Reading Guide",
        "link": "/architecture/reading-guide"
      },
      {
        "text": "Immutable Frames in Romacs",
        "link": "/architecture/learning-from-emacs"
      },
      {
        "text": "The Romacs Execution Environment",
        "link": "/architecture/execution-environment"
      },
      {
        "text": "Runtime and Lisp Machine",
        "link": "/architecture/runtime/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/architecture/runtime/"
          },
          {
            "text": "Responsibility Split",
            "link": "/architecture/runtime/responsibility-split"
          },
          {
            "text": "Rust Machine",
            "link": "/architecture/runtime/rust-machine"
          },
          {
            "text": "Emacs Lisp",
            "link": "/architecture/runtime/emacs-lisp"
          },
          {
            "text": "Editor State",
            "link": "/architecture/runtime/editor-state"
          },
          {
            "text": "Turns and Waits",
            "link": "/architecture/runtime/turns-and-waits"
          },
          {
            "text": "Live Images",
            "link": "/architecture/runtime/live-images"
          },
          {
            "text": "Worker VMs",
            "link": "/architecture/runtime/worker-vms"
          },
          {
            "text": "Compatibility",
            "link": "/architecture/runtime/compatibility"
          }
        ]
      },
      {
        "text": "Display and Rendering",
        "link": "/architecture/rendering/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/architecture/rendering/"
          },
          {
            "text": "Frame Pipeline",
            "link": "/architecture/rendering/frame-pipeline"
          },
          {
            "text": "Component Boundaries",
            "link": "/architecture/rendering/component-boundaries"
          },
          {
            "text": "Host Boundary",
            "link": "/architecture/rendering/host-boundary"
          },
          {
            "text": "External Surfaces",
            "link": "/architecture/rendering/external-surfaces"
          },
          {
            "text": "Failure and Backpressure",
            "link": "/architecture/rendering/failure-backpressure"
          }
        ]
      },
      {
        "text": "Concurrency",
        "link": "/architecture/concurrency/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/architecture/concurrency/"
          },
          {
            "text": "Mechanisms",
            "link": "/architecture/concurrency/mechanisms"
          },
          {
            "text": "Parking",
            "link": "/architecture/concurrency/parking"
          },
          {
            "text": "Buffer Claims",
            "link": "/architecture/concurrency/buffer-claims"
          },
          {
            "text": "Worker Isolation",
            "link": "/architecture/concurrency/worker-isolation"
          },
          {
            "text": "Process and Render Execution",
            "link": "/architecture/concurrency/process-render"
          },
          {
            "text": "Design Checks",
            "link": "/architecture/concurrency/design-checks"
          }
        ]
      },
      {
        "text": "Process and Services",
        "link": "/architecture/services/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/architecture/services/"
          },
          {
            "text": "Boundary Selection",
            "link": "/architecture/services/boundary-selection"
          },
          {
            "text": "Service Contract",
            "link": "/architecture/services/service-contract"
          },
          {
            "text": "Service Examples",
            "link": "/architecture/services/examples"
          },
          {
            "text": "Transport and Lifecycle",
            "link": "/architecture/services/transport-lifecycle"
          }
        ]
      },
      {
        "text": "Invariants",
        "link": "/architecture/invariants/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/architecture/invariants/"
          },
          {
            "text": "Dependencies",
            "link": "/architecture/invariants/dependencies"
          },
          {
            "text": "Ownership",
            "link": "/architecture/invariants/ownership"
          },
          {
            "text": "Compatibility",
            "link": "/architecture/invariants/compatibility"
          },
          {
            "text": "Native Code",
            "link": "/architecture/invariants/native-code"
          },
          {
            "text": "Services",
            "link": "/architecture/invariants/services"
          },
          {
            "text": "Change Checklist",
            "link": "/architecture/invariants/change-checklist"
          }
        ]
      },
      {
        "text": "Repository Map",
        "link": "/architecture/repository-map/",
        "collapsed": true,
        "items": [
          {
            "text": "Overview",
            "link": "/architecture/repository-map/"
          },
          {
            "text": "Core Application and Editor",
            "link": "/architecture/repository-map/core"
          },
          {
            "text": "Display and Content",
            "link": "/architecture/repository-map/display"
          },
          {
            "text": "Execution and Integration",
            "link": "/architecture/repository-map/execution"
          },
          {
            "text": "Tests and Governance",
            "link": "/architecture/repository-map/tests-governance"
          },
          {
            "text": "Top-level Structure",
            "link": "/architecture/repository-map/top-level"
          },
          {
            "text": "Documentation Site",
            "link": "/architecture/repository-map/docs-branch"
          }
        ]
      }
    ]
  }
]
