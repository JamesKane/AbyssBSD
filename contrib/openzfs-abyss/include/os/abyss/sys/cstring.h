/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#include <sys/types.h>
void *memcpy(void *, const void *, size_t);
void *memmove(void *, const void *, size_t);
void *memset(void *, int, size_t);
int memcmp(const void *, const void *, size_t);
void *memchr(const void *, int, size_t);
size_t strlen(const char *);
size_t strnlen(const char *, size_t);
int strcmp(const char *, const char *);
int strncmp(const char *, const char *, size_t);
char *strcpy(char *, const char *);
char *strncpy(char *, const char *, size_t);
size_t strlcpy(char *, const char *, size_t);
size_t strlcat(char *, const char *, size_t);
char *strcat(char *, const char *);
char *strncat(char *, const char *, size_t);
char *strchr(const char *, int);
char *strrchr(const char *, int);
char *strstr(const char *, const char *);
char *strpbrk(const char *, const char *);
size_t strspn(const char *, const char *);
size_t strcspn(const char *, const char *);
char *strsep(char **, const char *);
int bcmp(const void *, const void *, size_t);
#define bcopy(from, to, len) __builtin_memmove((to), (from), (len))
#define bzero(b, n) __builtin_memset((b), 0, (n))
void explicit_bzero(void *, size_t);
int strcoll(const char *, const char *);
int snprintf(char *, size_t, const char *, ...);
int vsnprintf(char *, size_t, const char *, va_list);
long strtol(const char *, char **, int);
unsigned long strtoul(const char *, char **, int);
long long strtoll(const char *, char **, int);
unsigned long long strtoull(const char *, char **, int);
int sscanf(const char *, const char *, ...);
int vsscanf(const char *, const char *, va_list);
typedef long long quad_t;
typedef unsigned long long u_quad_t;
quad_t strtoq(const char *, char **, int);
u_quad_t strtouq(const char *, char **, int);
