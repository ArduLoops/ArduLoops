-- A board can be made from a flight log (db::board_from_log): its parameter set then comes from the
-- log's PARM rows, not from a link. `source` says where the saved set came from: 'link', or
-- 'log:<log id>'. '' is a set saved before this column, which was always read from a link.
-- A set read from a link is never replaced by one from a log.
ALTER TABLE param_cache_meta ADD COLUMN source TEXT NOT NULL DEFAULT '';
