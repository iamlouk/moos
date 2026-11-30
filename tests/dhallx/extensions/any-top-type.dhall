-- `Any` is a top type: every type is a subtype of it, so any value checks
-- against an `Any` annotation, and `Any/from Any v` is well-typed.
-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: Any
Any/from Any { a = 1, b = "x" }
