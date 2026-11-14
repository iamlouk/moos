-- Regression: inlining a whole `let` chain must respect shadowing.
--
-- A binding's value can only reference the bindings before it, so a same-name
-- binder further down the chain must not capture that reference; and because
-- the substitution removes the chain binders, they add no de Bruijn depth to a
-- value's free variables when it is placed under the body's binders.
-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: { a = 42, b = 45, c = 52 }
(\(x : Natural) ->
  { a = let a = x let x = 1 in a
  , b = let a = x let x = 1 let b = x let x = 2 in a + b + x
  , c = let a = x let f = \(x : Natural) -> a + x let x = 1 in f 10
  }) 42
