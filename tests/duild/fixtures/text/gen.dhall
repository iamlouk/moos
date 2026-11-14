-- A stand-in for configs/def.dhall: a generator function over a target config.
-- `duild text` applies it and prints the resulting Text verbatim.
λ(cfg : { name : Text, arch : Text }) → "config ${cfg.name} for ${cfg.arch}\n"
