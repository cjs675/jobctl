# Product hypothesis: managed coding-agent runs

## Summary

jobctl, routerctl, and managed cloud sandboxes could form a paid service for running coding-agent tasks in isolated workspaces. A customer submits scoped work, watches progress and model spend, then reviews a patch or branch when the run finishes.

> Run coding-agent tasks in isolated cloud workspaces, see progress and cost, and review a patch when each task finishes.

This is a product hypothesis, not a validated business plan. The first goal is to test whether a specific buyer will pay for this outcome. Keep any distributed-storage or PostgreSQL work on a separate jobctl branch. The current jobctl branch remains unchanged by this exploration.

## Product shape

- **jobctl** manages task assignment, worker lifecycle, progress, and review.
- **routerctl** routes model requests and records usage where reliable usage data is available.
- **Sandbox providers** supply isolated machines for worker execution.
- **A durable control plane** stores task state, events, claims, and results. PostgreSQL is one possible backend, not a product requirement or cloud-specific commitment.

Keep task state authoritative in the durable store. A message broker can notify nodes that work is available, while nodes verify eligibility and claim work before execution. Start with database-backed claims and polling unless a pilot demonstrates a need for a separate broker. If a broker is added, design for redelivery and make task transitions idempotent.

Sandbox machines run worker CLIs and hold local checkouts and worktrees. They should receive narrowly scoped credentials, report progress and results, and be destroyed or suspended only after task state and artifacts are safely persisted. Provider-neutral interfaces are useful, but every additional sandbox, model, and database provider increases engineering and support costs.

## Initial customer hypothesis

Potential early buyers include small engineering teams, software agencies, and consultants that want parallel AI-assisted work without giving agents broad access to developer laptops. The first product should target one buyer and one recurring job type rather than promise a general agent platform.

The differentiation needs to be concrete. Candidates include reliable cross-provider execution, a review workflow teams trust, client-project isolation, or useful model and sandbox cost controls. Broad provider support by itself is unlikely to be enough.

## Business risks

- **Unit economics:** sandbox runtime, storage, network transfer, model calls, and support can consume margin. Routing and accounting help measure costs but do not ensure profitable pricing.
- **Trust and security:** customer repositories and secrets require strong isolation, scoped credentials, audit trails, and reliable cleanup.
- **Reliability:** agents can stall, ask questions, lose provider sessions, or leave partial changes. Recovery must preserve work and avoid harmful duplicate execution.
- **Session continuity:** disposable machines are attractive for isolation and cost control, but resumed coding sessions may need persistent workspaces or durable checkpoints.
- **Provider dependence:** APIs, availability, and prices change. Adapters reduce coupling but create compatibility and support work.
- **Customer acquisition:** infrastructure success does not show that teams will adopt or pay enough to cover operations and support.

## Low-cost validation plan

1. Choose one buyer and one recurring, scoped task type.
2. Interview a few teams about current agent workflows, security concerns, coordination pain, and existing spend.
3. Offer a narrow pilot with one worker backend and one sandbox provider. Manual provisioning and recovery are acceptable during the pilot.
4. Measure completion rate, time saved, review acceptance, sandbox cost, model cost, and support effort per run.
5. Seek payment or a concrete pilot commitment. Positive feedback alone is weak evidence of willingness to buy.

## Prototype boundary

The first end-to-end prototype should accept a task, run one existing worker backend in one sandbox provider, show progress and cost, and produce a reviewable result. Test task claiming and recovery across node failure. Keep the broker, broad provider matrix, and fleet automation out until the pilot identifies a need.

Do not integrate PostgreSQL or other distributed-storage work into the current jobctl branch. If the prototype proceeds, build it on a separate branch and keep the storage interface provider-agnostic. PostgreSQL services from Azure, AWS, GCP, and vendors such as Neon are candidates. SQLite-compatible services such as Turso may need a distinct implementation or compatibility layer.

## Assessment

The concept is promising enough to prototype and validate with potential customers. It is too early to invest in a broad platform. The best first product experiment is a managed, reviewable coding-task run in a sandbox. Infrastructure choices should follow evidence from that experiment.
