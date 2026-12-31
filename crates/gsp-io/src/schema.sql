-- .gsp project file. Entities are stored as JSON so a new optional field needs no migration.
create table if not exists meta   (key text primary key, value text not null);
create table if not exists piece  (id integer primary key, ord integer not null, body text not null);
create table if not exists seam   (id integer primary key, ord integer not null, body text not null);
create table if not exists fabric (id integer primary key, ord integer not null, body text not null);
create table if not exists asset  (id integer primary key, name text not null, bytes blob not null);
-- One row per piece: draped positions as little-endian f32 xyz, valid only for the mesh hash beside it.
create table if not exists drape  (piece integer primary key references piece(id) on delete cascade,
                                   mesh_hash integer not null, xyz blob not null);
