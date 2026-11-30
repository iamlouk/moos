-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: Some 42
let f : Any -> Optional Natural = λ(x : Any) -> Any/to Natural x in f (Any/from Natural 42)
