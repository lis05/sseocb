#include <uart.h>
#include <misc.h>
#include <stdlib.h>
#include <string.h>

#define TABLE_SIZE 16

typedef struct kv_node {
    char *key;
    int val;
    struct kv_node *next;
} kv_node_t;

typedef struct {
    kv_node_t *buckets[TABLE_SIZE];
    int count;
} kv_db_t;

__attribute__((noinline))
static unsigned int hash_string(const char *str) {
    unsigned int hash = 5381;
    while (*str) {
        hash = ((hash << 5) + hash) + (unsigned char)*str++;
    }
    return hash;
}

__attribute__((noinline))
static int key_equals(const char *a, const char *b) {
    return strcmp(a, b) == 0;
}

__attribute__((noinline))
static char *clone_string(const char *src) {
    size_t len = strlen(src);
    char *copy = (char *)malloc(len + 1);
    if (!copy) return NULL;
    memcpy(copy, src, len + 1);
    return copy;
}

__attribute__((noinline))
static kv_node_t *db_node_create(const char *key, int val) {
    kv_node_t *node = (kv_node_t *)malloc(sizeof(kv_node_t));
    if (!node) return NULL;
    node->key = clone_string(key);
    if (!node->key) {
        free(node);
        return NULL;
    }
    node->val = val;
    node->next = NULL;
    return node;
}

__attribute__((noinline))
static void db_node_free(kv_node_t *node) {
    if (!node) return;
    if (node->key) free(node->key);
    free(node);
}

__attribute__((noinline))
static void db_init(kv_db_t *db) {
    for (int i = 0; i < TABLE_SIZE; i++) {
        db->buckets[i] = NULL;
    }
    db->count = 0;
}

__attribute__((noinline))
static int db_set(kv_db_t *db, const char *key, int val) {
    unsigned int idx = hash_string(key) % TABLE_SIZE;
    kv_node_t *cur = db->buckets[idx];
    while (cur) {
        if (key_equals(cur->key, key)) {
            cur->val = val;
            return 0; // updated
        }
        cur = cur->next;
    }
    kv_node_t *node = db_node_create(key, val);
    if (!node) return -1;
    node->next = db->buckets[idx];
    db->buckets[idx] = node;
    db->count++;
    return 1; // inserted
}

__attribute__((noinline))
static int db_get(const kv_db_t *db, const char *key, int *out_val) {
    unsigned int idx = hash_string(key) % TABLE_SIZE;
    kv_node_t *cur = db->buckets[idx];
    while (cur) {
        if (key_equals(cur->key, key)) {
            if (out_val) *out_val = cur->val;
            return 1;
        }
        cur = cur->next;
    }
    return 0;
}

__attribute__((noinline))
static int db_delete(kv_db_t *db, const char *key) {
    unsigned int idx = hash_string(key) % TABLE_SIZE;
    kv_node_t *cur = db->buckets[idx];
    kv_node_t *prev = NULL;
    while (cur) {
        if (key_equals(cur->key, key)) {
            if (prev) {
                prev->next = cur->next;
            } else {
                db->buckets[idx] = cur->next;
            }
            db_node_free(cur);
            db->count--;
            return 1;
        }
        prev = cur;
        cur = cur->next;
    }
    return 0;
}

__attribute__((noinline))
static int db_contains(const kv_db_t *db, const char *key) {
    int dummy = 0;
    return db_get(db, key, &dummy);
}

__attribute__((noinline))
static void db_clear(kv_db_t *db) {
    for (int i = 0; i < TABLE_SIZE; i++) {
        kv_node_t *cur = db->buckets[i];
        while (cur) {
            kv_node_t *next = cur->next;
            db_node_free(cur);
            cur = next;
        }
        db->buckets[i] = NULL;
    }
    db->count = 0;
}

__attribute__((noinline))
static int query_bulk_insert(kv_db_t *db, const char **keys, const int *vals, int n) {
    int inserted = 0;
    for (int i = 0; i < n; i++) {
        if (db_set(db, keys[i], vals[i]) >= 0) {
            inserted++;
        }
    }
    return inserted;
}

__attribute__((noinline))
static int query_point_lookup(const kv_db_t *db, const char *key, int default_val) {
    int val = 0;
    if (db_get(db, key, &val)) {
        return val;
    }
    return default_val;
}

__attribute__((noinline))
static int query_increment(kv_db_t *db, const char *key, int delta) {
    int val = 0;
    if (!db_get(db, key, &val)) {
        val = 0;
    }
    val += delta;
    db_set(db, key, val);
    return val;
}

__attribute__((noinline))
static int query_range_sum(const kv_db_t *db, const char **keys, int n) {
    int total = 0;
    for (int i = 0; i < n; i++) {
        int val = 0;
        if (db_get(db, keys[i], &val)) {
            total += val;
        }
    }
    return total;
}

__attribute__((noinline))
static int simulate_workload(kv_db_t *db) {
    const char *initial_keys[] = {
        "alpha", "beta", "gamma", "delta", "epsilon",
        "zeta", "eta", "theta", "iota", "kappa"
    };
    int initial_vals[] = {10, 20, 30, 40, 50, 60, 70, 80, 90, 100};
    int n_initial = 10;

    // 1. Bulk insert
    query_bulk_insert(db, initial_keys, initial_vals, n_initial);

    int checksum = 0;

    // 2. Read and modify workload
    for (int iter = 0; iter < 8; iter++) {
        // Point lookups
        for (int k = 0; k < n_initial; k++) {
            checksum += query_point_lookup(db, initial_keys[k], -1);
        }

        // Increments
        query_increment(db, "alpha", 5);
        query_increment(db, "gamma", 15);
        query_increment(db, "iota", -10);

        // Range sum
        checksum += query_range_sum(db, initial_keys, 5);

        // Temporary key insertion and deletion
        db_set(db, "temp_key", iter + 100);
        if (db_contains(db, "temp_key")) {
            checksum += query_point_lookup(db, "temp_key", 0);
        }
        db_delete(db, "temp_key");
    }

    return checksum;
}

__attribute__((noinline))
static void print_result(const char *prefix, int val) {
    uart_puts(prefix);
    uart_print_int(val);
    uart_putc('\n');
}

void _start(void) {
    kv_db_t db;
    db_init(&db);

    int result = simulate_workload(&db);
    print_result("CHECKSUM: ", result);
    print_result("REMAINING: ", db.count);

    db_clear(&db);
    print_result("FINAL: ", db.count);

    exit(0);
}
